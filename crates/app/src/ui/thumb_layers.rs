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
    /// 只读查询当前缩略图就绪态并维护「最近真就绪路径」用于同图旧位图过渡。
    pub(crate) fn thumb_slot_presentation(
        &mut self,
        id: &str,
        thumb: Option<&Path>,
        cx: &App,
    ) -> ThumbPresentation {
        let previous = self.presentation.thumb_displayed_path.get(id).cloned();
        let presentation = self
            .library
            .image_cache
            .read(cx)
            .thumb_presentation(thumb, previous.as_deref());
        if presentation.current_ready
            && let Some(path) = thumb
        {
            self.presentation
                .thumb_displayed_path
                .insert(id.to_string(), path.to_path_buf());
        }
        presentation
    }

    /// Quiet/外部库卡片只读查询主池已就绪位图句柄（不触发加载）。
    pub(crate) fn quiet_ready_image(
        &self,
        path: Option<&Path>,
        cx: &App,
    ) -> Option<Arc<RenderImage>> {
        path.and_then(|path| self.library.image_cache.read(cx).ready_image(path))
    }
}
