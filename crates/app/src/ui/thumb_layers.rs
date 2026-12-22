//! 缩略图分层绘制与只读就绪查询：暖图直出、冷路径保留底色、同图旧位图过渡。

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::*;

use crate::image_cache::{BudgetedImageCache, ThumbPresentation};
use crate::ui::widgets::asset_img;
use crate::AppView;

fn clone_fit(fit: &ObjectFit) -> ObjectFit {
    match fit {
        ObjectFit::Fill => ObjectFit::Fill,
        ObjectFit::Contain => ObjectFit::Contain,
        ObjectFit::Cover => ObjectFit::Cover,
        ObjectFit::ScaleDown => ObjectFit::ScaleDown,
        ObjectFit::None => ObjectFit::None,
    }
}

fn styled_thumb(image: Img, radius: f32, top_only: bool, fit: &ObjectFit) -> Img {
    let image = image
        .absolute()
        .inset_0()
        .size_full()
        .object_fit(clone_fit(fit));
    if top_only {
        image.rounded_t(px(radius))
    } else {
        image.rounded(px(radius))
    }
}


/// 卡片/列表真实渲染决策计划：占位底色与淡入跳过只认位图就绪状态，绝不按路径存在与否判断。
#[derive(Clone, Debug)]
pub(crate) struct ThumbLayerPlan {
    pub(crate) presentation: ThumbPresentation,
    pub(crate) show_backdrop: bool,
    pub(crate) reveal_ready: bool,
}

/// `tiles.rs`/`rows.rs` 共用生产决策函数：构造真实就绪计划，冷/失败保持底色，就绪当帧直出不淡入。
pub(crate) fn thumb_layer_plan(
    thumb: Option<&Path>,
    cache: &BudgetedImageCache,
    previous: Option<&Path>,
) -> ThumbLayerPlan {
    let presentation = cache.thumb_presentation(thumb, previous);
    ThumbLayerPlan {
        show_backdrop: !presentation.current_ready,
        reveal_ready: presentation.reveal_ready(),
        presentation,
    }
}

/// 主图库/剪藏卡片缩略图内容层（父容器需 `relative` 且有确定尺寸）。
/// 顺序：同图旧就绪位图（垫底过渡）→ 当前就绪位图 → 冷路径异步 `<img>`（触发加载）。
pub(crate) fn layered_thumb(
    thumb: Option<&Path>,
    presentation: &ThumbPresentation,
    cache: &Entity<BudgetedImageCache>,
    radius: f32,
    top_only: bool,
    fit: ObjectFit,
) -> Vec<AnyElement> {
    let mut layers = Vec::new();
    if let Some(image) = presentation.fallback_image.clone() {
        layers.push(styled_thumb(img(image), radius, top_only, &fit).into_any_element());
    }
    if let Some(image) = presentation.current_image.clone() {
        layers.push(styled_thumb(img(image), radius, top_only, &fit).into_any_element());
    } else if let Some(path) = thumb {
        layers.push(
            styled_thumb(asset_img(path), radius, top_only, &fit)
                .image_cache(cache)
                .into_any_element(),
        );
    }
    layers
}

/// Quiet/外部库卡片图片层：已展示过的热图复挂不重播淡入；冷路径仍走主池异步加载。
pub(crate) fn quiet_thumb(
    path: Option<&Path>,
    ready_image: Option<Arc<RenderImage>>,
    cache: &Entity<BudgetedImageCache>,
    radius: f32,
    fit: ObjectFit,
    fade_key: &str,
    animate: bool,
) -> Option<AnyElement> {
    if let Some(image) = ready_image {
        let styled = img(image)
            .absolute()
            .inset_0()
            .size_full()
            .rounded(px(radius))
            .object_fit(fit);
        return Some(if animate {
            styled
                .with_animation(
                    ElementId::Name(format!("qg-fade:{fade_key}").into()),
                    Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
                    |element, delta| element.opacity(delta),
                )
                .into_any_element()
        } else {
            styled.into_any_element()
        });
    }
    let path = path?;
    Some(
        asset_img(path)
            .absolute()
            .inset_0()
            .size_full()
            .rounded(px(radius))
            .object_fit(fit)
            .image_cache(cache)
            .into_any_element(),
    )
}

impl AppView {
    /// 只读查询当前缩略图就绪计划并维护「最近真就绪路径」用于同图旧位图过渡。
    pub(crate) fn thumb_slot_plan(
        &mut self,
        id: &str,
        thumb: Option<&Path>,
        cx: &App,
    ) -> ThumbLayerPlan {
        let previous = self.presentation.thumb_displayed_path.get(id).cloned();
        let plan = thumb_layer_plan(
            thumb,
            &self.library.image_cache.read(cx),
            previous.as_deref(),
        );
        if plan.presentation.current_ready
            && let Some(path) = thumb
        {
            self.presentation
                .thumb_displayed_path
                .insert(id.to_string(), path.to_path_buf());
        }
        plan
    }
}
