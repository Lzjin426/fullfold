//! Logseq / 思源笔记单色品牌图标。
//!
//! 图形取自官方矢量资源并转为 `currentColor`，与 Obsidian / Eagle 图标同样随传入颜色适配亮暗：
//! - Logseq：官网 `logo-dots.9002424f.svg`（三枚椭圆）
//! - 思源笔记：官方仓库 `app/src/assets/icon.svg`（四段折带）

use gpui_kit::*;

/// Logseq 官方三椭圆标志（`https://logseq.com/logo-dots.9002424f.svg`）。
const LOGSEQ_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 49 46" fill="currentColor"><ellipse rx="7.024" ry="4.428" transform="matrix(.98886 -.14882 .0688 .99763 27.047 6.967)" fill="currentColor"/><ellipse rx="6.3" ry="7.202" transform="matrix(-.49585 .86841 -.82572 -.56408 9.071 10.4)" fill="currentColor"/><ellipse rx="16.609" ry="13.078" transform="matrix(.98707 .16027 -.23914 .97098 28.51 29.974)" fill="currentColor"/></svg>"#;

/// 思源笔记官方四段折带标志（`siyuan-note/siyuan` `app/src/assets/icon.svg`）。
const SIYUAN_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" fill="currentColor"><path d="M37.052 371.676l269.857-269.857v550.507l-269.857 269.857z"/><path d="M306.909 101.818l205.091 205.091v550.507l-205.091-205.091z"/><path d="M512 306.909l205.091-205.091v550.507l-205.091 205.091z"/><path d="M717.091 101.818l269.857 269.857v550.507l-269.857-269.857z"/></svg>"#;

fn brand_icon(svg: &'static [u8], size: f32, color: Hsla) -> AnyElement {
    div()
        .flex_shrink_0()
        .w(px(size))
        .h(px(size))
        .child(
            gpui_kit::component::Icon::default()
                .data(svg)
                .text_color(color)
                .size(px(size)),
        )
        .into_any_element()
}

pub(super) fn logseq_icon(size: f32, color: Hsla) -> AnyElement {
    brand_icon(LOGSEQ_SVG, size, color)
}

pub(super) fn siyuan_icon(size: f32, color: Hsla) -> AnyElement {
    brand_icon(SIYUAN_SVG, size, color)
}
