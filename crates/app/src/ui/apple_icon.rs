//! Apple 正式单色标志：仅用于「iCloud 照片」仓库/图库图标，区别于云端按需加载云朵。

use gpui_kit::*;

pub(crate) const APPLE_SVG: &[u8] = include_bytes!("../../../../assets/icons/apple.svg");

pub(crate) fn apple_icon(size: f32, color: Hsla) -> impl IntoElement {
    div().flex_shrink_0().w(px(size)).h(px(size)).child(
        gpui_kit::component::Icon::default()
            .data(APPLE_SVG)
            .text_color(color)
            .size(px(size)),
    )
}
