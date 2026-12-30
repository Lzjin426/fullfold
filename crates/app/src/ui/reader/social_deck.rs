//! X / 小红书多图轮播图集：作为正文 `TextView` 滚动流首块渲染。
//!
//! 占位注释由 `IndentMap` 以偏移 `0..0` 插入记录，原文与划词高亮/批注/目录/查找
//! 偏移保持零偏差；舞台用 `ObjectFit::Contain` 完整展示原比例，不裁切竖版长图或横图。

use gpui_kit::component::text::{
    MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast,
};
use gpui_kit::component::{h_flex, v_flex};

use crate::image_adopt::canonical_dest_key;
use crate::palette::{
    RADIUS_CARD, RADIUS_CHIP, RADIUS_PILL, alpha_mul, inner_border_radius,
};
use crate::reader_images::ReaderImageResolver;
use crate::ui::metrics::{SPACE_4, SPACE_6, SPACE_8, TEXT_BADGE, TEXT_BODY, TEXT_CAPTION};

use super::social::{
    SOCIAL_DECK_COMMENT, SocialDeckNav, SocialMediaSlot,
};
use super::*;

pub(crate) const SOCIAL_DECK_NAME: &str = "fullfold-social-deck";

/// 占位注释是否为本模块的社交图集块。
pub(crate) fn is_social_deck_comment(raw: &str) -> bool {
    raw.trim() == SOCIAL_DECK_COMMENT
}

/// 图集舞台高度：按内容列宽换算并夹紧到稳定范围，切换图片时行高不跳动。
pub(crate) fn social_stage_height(content_w: f32) -> f32 {
    (content_w * 0.56).clamp(220.0, 360.0)
}

/// 竖长图判定阈值（高/宽）：超过 2:3 的极端竖长图走宽度优先的顶部预览 + 展开/收起；
/// 横图、方图、3:4 等常规比例仍保持原舞台 `Contain` 完整展示。
pub(crate) const SOCIAL_LONG_IMAGE_ASPECT: f32 = 1.5;

/// 社交图集舞台的呈现模式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SocialStageKind {
    /// 普通图：固定舞台高度，`Contain` 居中完整展示（保持旧行为）。
    Contain,
    /// 竖长图收起态：按正文宽度等比缩到目标宽度，从图顶裁出预览高度。
    LongCollapsed,
    /// 竖长图展开态：按正文宽度等比显示全长，随正文滚动（不设图内滚动）。
    LongExpanded,
}

/// 舞台布局计划：高度、媒体尺寸与顶部对齐语义的唯一计算入口（供单测断言）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SocialStagePlan {
    pub(crate) kind: SocialStageKind,
    /// 舞台可见高度（收起态为预览高度，展开态为全长）。
    pub(crate) height: f32,
    /// 竖长图按正文宽度等比缩放后的完整媒体宽高；普通图无固定尺寸（`Contain`）。
    pub(crate) image_width: f32,
    pub(crate) image_height: f32,
}

impl SocialStagePlan {
    pub(crate) fn is_long(self) -> bool {
        self.kind != SocialStageKind::Contain
    }
    pub(crate) fn expanded(self) -> bool {
        self.kind == SocialStageKind::LongExpanded
    }
    /// 竖长图从顶部开始显示（普通图仍由 `Contain` 居中）。
    pub(crate) fn top_aligned(self) -> bool { self.is_long() }
}

/// 计算当前槽位的舞台计划；尺寸未知或普通比例退回旧 `Contain` 舞台。
pub(crate) fn social_stage_plan(
    content_w: f32,
    stage_h: f32,
    dimensions: Option<(u32, u32)>,
    expanded: bool,
) -> SocialStagePlan {
    let contain = SocialStagePlan {
        kind: SocialStageKind::Contain,
        height: if stage_h.is_finite() { stage_h } else { 0.0 },
        image_width: 0.0,
        image_height: 0.0,
    };
    if !content_w.is_finite() || content_w < 1.0 || !stage_h.is_finite() {
        return contain;
    }
    let Some((width, height)) = dimensions.filter(|(w, h)| *w > 0 && *h > 0) else {
        return contain;
    };
    let (width, height) = (width as f32, height as f32);
    if height <= width * SOCIAL_LONG_IMAGE_ASPECT {
        return contain;
    }
    let full_h = (content_w * height / width).round().max(1.0);
    if !full_h.is_finite() || full_h <= stage_h + 0.5 {
        return contain;
    }
    SocialStagePlan {
        kind: if expanded {
            SocialStageKind::LongExpanded
        } else {
            SocialStageKind::LongCollapsed
        },
        height: if expanded { full_h } else { stage_h },
        image_width: content_w,
        image_height: full_h,
    }
}

/// 当前本地槽位的像素尺寸：优先阅读器后台探测表，其次 `inline_images` / 封面记录。
pub(crate) fn social_slot_dimensions(
    item: Option<&Item>,
    dimensions: &std::collections::HashMap<String, (u32, u32)>,
    dest: &str,
) -> Option<(u32, u32)> {
    let trim = dest.trim();
    if trim.is_empty() {
        return None;
    }
    let valid = |(w, h): (u32, u32)| (w > 0 && h > 0).then_some((w, h));
    if let Some(found) = dimensions.get(trim).copied().and_then(valid) {
        return Some(found);
    }
    let wanted = canonical_dest_key(trim);
    if let Some(found) = dimensions
        .iter()
        .find(|(key, _)| !wanted.is_empty() && canonical_dest_key(key) == wanted)
        .and_then(|(_, dims)| valid(*dims))
    {
        return Some(found);
    }
    let item = item?;
    if let Some(found) = item
        .inline_images
        .iter()
        .find(|image| image.path.trim() == trim || (!wanted.is_empty() && canonical_dest_key(&image.path) == wanted))
        .and_then(|image| valid((image.width, image.height)))
    {
        return Some(found);
    }
    if let Some(cover) = item.cover.as_deref()
        && (cover.trim() == trim || (!wanted.is_empty() && canonical_dest_key(cover) == wanted))
    {
        return valid((item.width, item.height));
    }
    None
}

/// 社交图集在正文 TextView 虚拟列表中的块下标（头部块占 0 时图集是 1）。
pub(crate) fn social_deck_block_index(item: Option<&Item>) -> usize {
    super::head_block::deck_block_index(item.is_some_and(super::head_block::include_reader_head))
}

/// 当前槽位是否确认为动图（用于方案 A 纯图形 Live 标识）；静态与未知返回 false。
pub(crate) fn social_slot_is_animated(resolver: &ReaderImageResolver, dest: &str) -> bool {
    let Some(original) = resolver.local_original_path(dest) else {
        return false;
    };
    let ext = original
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    matches!(
        crate::animated_images::cached_animated_probe(&original).map(|probe| probe.state),
        Some(crate::media_sniff::AnimationState::Animated(_))
    ) || crate::media_sniff::ext_is_always_animated(ext)
}

/// 点击主图打开灯箱的目标路径：本地静态图与动图原件均可打开
/// （动图在灯箱内有界播放，绝不在此拦截 `is_animated_image_file`）。
pub(crate) fn social_stage_click_path(
    resolver: &ReaderImageResolver,
    dest: &str,
) -> Option<std::path::PathBuf> {
    crate::reader_images::clickable_image_path(resolver, dest)
}

/// 图集占位块节点数据：槽位列表（顺序与正文出现顺序一致）。
#[derive(Clone)]
struct SocialDeckNode {
    slots: Vec<SocialMediaSlot>,
}

/// 社交多图轮播图集块插件：认领 `SOCIAL_DECK_COMMENT`，在正文滚动流内渲染。
pub(crate) struct SocialDeckPlugin {
    weak: WeakEntity<AppView>,
    content_w: f32,
    slots: Vec<SocialMediaSlot>,
}

impl SocialDeckPlugin {
    pub(crate) fn new(
        weak: WeakEntity<AppView>,
        content_w: f32,
        slots: Vec<SocialMediaSlot>,
    ) -> Self {
        Self {
            weak,
            content_w,
            slots,
        }
    }
}

/// 主图舞台内的媒体：动图走有界播放（自带方案 A Live 角标），静态/回退走安全静态源。
/// `sized` 为竖长图按正文宽度等比缩放后的完整尺寸（从舞台左上角顶部对齐），
/// `None` 保持旧 `Contain` 居中完整展示。
fn social_stage_media(
    resolver: &ReaderImageResolver,
    dest: &str,
    inner_radius: f32,
    sized: Option<(f32, f32)>,
    window: &mut Window,
    cx: &mut App,
) -> (AnyElement, bool) {
    let animated = crate::ui::animated_image::animated_or_none(
        window,
        cx,
        &format!("social-deck:{dest}"),
        resolver.local_original_path(dest),
        resolver.static_override(dest),
        ObjectFit::Contain,
        inner_radius,
        false,
    );
    if let Some(animated) = animated {
        let wrap = div().absolute().child(animated);
        let wrap = match sized {
            Some((width, height)) => wrap
                .top(px(0.))
                .left(px(0.))
                .w(px(width))
                .h(px(height)),
            None => wrap.inset_0().size_full(),
        };
        return (wrap.into_any_element(), false);
    }
    let media = img(crate::reader_images::safe_static_source(resolver, dest))
        .absolute()
        .object_fit(ObjectFit::Contain)
        .rounded(px(inner_radius));
    let media = match sized {
        Some((width, height)) => media
            .top(px(0.))
            .left(px(0.))
            .w(px(width))
            .h(px(height)),
        None => media.inset_0().size_full(),
    };
    // 未解码的动效格式（如 AVIF）回退静态首帧时仍保留纯图形 Live 标识。
    let live_badge = social_slot_is_animated(resolver, dest);
    (media.into_any_element(), live_badge)
}

fn thumb_live_badge() -> Div {
    div()
        .absolute()
        .top(px(3.))
        .left(px(3.))
        .w(px(13.))
        .h(px(13.))
        .rounded(px(RADIUS_PILL))
        .bg(hsla(0., 0., 0., 0.34))
        .flex()
        .items_center()
        .justify_center()
        .child(crate::ui::widgets::live_motion_icon(10., hsla(0., 0., 1., 0.96)))
}

#[allow(clippy::too_many_arguments)]
fn nav_button(
    weak: WeakEntity<AppView>,
    id: &'static str,
    icon: IconName,
    is_left: bool,
    nav: SocialDeckNav,
    count: usize,
    bg: Hsla,
    hover: Hsla,
) -> Stateful<Div> {
    let btn = div()
        .id(id)
        .absolute()
        .w(px(30.))
        .h(px(30.))
        .rounded(px(15.))
        .bg(bg)
        .hover(move |s| s.bg(hover))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .occlude()
        .child(icon_el(icon, 15., rgb(0xFFFFFF).into()))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            let _ = weak.update(cx, |app, cx| app.apply_social_deck_nav(nav, count, cx));
        });
    if is_left {
        btn.left(px(SPACE_8))
    } else {
        btn.right(px(SPACE_8))
    }
}

impl MarkdownPlugin for SocialDeckPlugin {
    fn name(&self) -> &str {
        SOCIAL_DECK_NAME
    }

    fn is_block(&self) -> bool {
        true
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::Html(html) = node else {
            return None;
        };
        if !is_social_deck_comment(&html.value) || self.slots.len() < 2 {
            return None;
        }
        Some(
            MarkdownNode::new(
                SOCIAL_DECK_NAME,
                SocialDeckNode {
                    slots: self.slots.clone(),
                },
            )
            .text("")
            .markdown(cx.node_source(node).unwrap_or_default()),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(data) = node.data::<SocialDeckNode>() else {
            return div().into_any_element();
        };
        let slots = &data.slots;
        let count = slots.len();
        if count < 2 {
            return div().into_any_element();
        }
        let Some(entity) = self.weak.upgrade() else {
            return div().into_any_element();
        };
        let (
            p,
            active_ix,
            active_dims,
            expanded,
            dir,
            overrides,
            social_thumbs,
            focused_dest,
            source_url,
            item_id,
            adopt_state,
            adopt_pending,
        ) = {
            let app = entity.read(cx);
            let Some(clip) = app.clip_reader.as_ref() else {
                return div().into_any_element();
            };
            let Some(item) = clip.item.as_ref() else {
                return div().into_any_element();
            };
            let active_ix = clip.social_media_ix.min(count - 1);
            let (adopt_state, adopt_pending, active_dims) = match &slots[active_ix] {
                SocialMediaSlot::Local { dest, .. } => (
                    clip.image_adopt.status_for(dest).cloned(),
                    clip.image_adopt.is_pending(dest),
                    social_slot_dimensions(Some(item), &clip.image_dimensions, dest),
                ),
                SocialMediaSlot::Missing { .. } => (None, false, None),
            };
            (
                app.palette,
                active_ix,
                active_dims,
                clip.social_deck_expanded,
                clip.dir.clone(),
                clip.image_overrides.clone(),
                clip.social_thumbs.clone(),
                clip.focused_image_dest.clone(),
                item.open_source_url().map(str::to_string),
                item.id.clone(),
                adopt_state,
                adopt_pending,
            )
        };
        let resolver = ReaderImageResolver::new(dir, overrides);
        let active_slot = &slots[active_ix];
        let active_focused = matches!(
            (active_slot, focused_dest.as_deref()),
            (SocialMediaSlot::Local { dest, .. }, Some(focused))
                if !focused.is_empty()
                    && canonical_dest_key(focused) == canonical_dest_key(dest)
        );
        let stage_h = social_stage_height(self.content_w);
        let plan = social_stage_plan(self.content_w, stage_h, active_dims, expanded);
        let media_size = plan
            .is_long()
            .then_some((plan.image_width, plan.image_height));
        let stage_inner_r = inner_border_radius(RADIUS_CARD, 1.0);
        let nav_bg = alpha_mul(rgb(0x111113).into(), 0.56);
        let nav_hover = alpha_mul(rgb(0x111113).into(), 0.78);

        let stage_body: AnyElement = match active_slot {
            SocialMediaSlot::Local { dest, .. } => {
                let weak_click = self.weak.clone();
                let dest_click = dest.clone();
                let resolver_click = resolver.clone();
                let (media, extra_live_badge) = social_stage_media(
                    &resolver,
                    dest,
                    stage_inner_r,
                    media_size,
                    window,
                    cx,
                );
                let mut body = div()
                    .id("rp:social-stage-open")
                    .relative()
                    .size_full()
                    .rounded(px(stage_inner_r))
                    .overflow_hidden()
                    .cursor_pointer()
                    .child(media)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        let Some(path) = social_stage_click_path(&resolver_click, &dest_click)
                        else {
                            return;
                        };
                        let dest = dest_click.clone();
                        let _ = weak_click.update(cx, |app, cx| {
                            app.open_clean_image_preview(path, &dest, cx);
                        });
                    });
                if extra_live_badge {
                    body = body.child(crate::ui::widgets::animated_corner_badge(8., 8.));
                }
                body.into_any_element()
            }
            SocialMediaSlot::Missing { index, .. } => {
                let weak_open = self.weak.clone();
                let mut gap = v_flex()
                    .id("rp:social-stage-missing")
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(SPACE_6))
                    .child(icon_el(IconName::ImageOff, 24., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(TEXT_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_secondary)
                            .child(crate::i18n::tf(
                                "第 {n} 张图片未保存",
                                &[("n", (index + 1).to_string())],
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(TEXT_CAPTION))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("已保留原来的位置")),
                    );
                if let Some(u) = source_url.clone() {
                    let url = u.clone();
                    gap = gap.child(
                        div()
                            .id("rp:social-gap-open")
                            .mt(px(SPACE_4))
                            .px(px(10.))
                            .py(px(SPACE_4))
                            .rounded(px(RADIUS_PILL))
                            .border_1()
                            .border_color(p.divider)
                            .bg(p.canvas)
                            .cursor_pointer()
                            .text_size(px(TEXT_CAPTION))
                            .text_color(p.text)
                            .hover(|s| s.bg(p.subtle))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(crate::i18n::t("打开原文"))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let url = url.clone();
                                let _ = weak_open.update(cx, |app, cx| {
                                    app.bg.send(Job::OpenUrl(url));
                                    cx.notify();
                                });
                            }),
                    );
                }
                gap.into_any_element()
            }
        };

        let mut stage = div()
            .relative()
            .w_full()
            .h(px(plan.height))
            .rounded(px(RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(if active_focused { p.accent } else { p.divider })
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .child(stage_body)
            .child(
                div()
                    .absolute()
                    .top(px(SPACE_8))
                    .right(px(SPACE_8))
                    .px(px(SPACE_8))
                    .py(px(2.))
                    .rounded(px(RADIUS_PILL))
                    .bg(nav_bg)
                    .text_size(px(TEXT_BADGE))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(0xFFFFFF))
                    .child(format!("{} / {}", active_ix + 1, count)),
            );
        if active_ix > 0 {
            stage = stage.child(nav_button(
                self.weak.clone(),
                "rp:social-deck-prev",
                IconName::ChevronLeft,
                true,
                SocialDeckNav::Prev,
                count,
                nav_bg,
                nav_hover,
            ));
        }
        if active_ix + 1 < count {
            stage = stage.child(nav_button(
                self.weak.clone(),
                "rp:social-deck-next",
                IconName::ChevronRight,
                false,
                SocialDeckNav::Next,
                count,
                nav_bg,
                nav_hover,
            ));
        }
        // 竖长图：仅提供单一展开/收起控件，不设图内滚动、不截获滚轮、不带对照切换。
        if plan.is_long() {
            let weak_toggle = self.weak.clone();
            let next_expanded = !plan.expanded();
            let toggle_fg: Hsla = hsla(0., 0., 1., 1.);
            let (icon, label) = if plan.expanded() {
                (IconName::ChevronUp, crate::i18n::t("收起"))
            } else {
                (IconName::ChevronDown, crate::i18n::t("展开长图"))
            };
            let toggle = div()
                .id("rp:social-long-toggle")
                .absolute()
                .bottom(px(SPACE_8))
                .left(px(0.))
                .right(px(0.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("rp:social-long-toggle-btn")
                        .px(px(12.))
                        .py(px(5.))
                        .rounded(px(RADIUS_PILL))
                        .bg(nav_bg)
                        .hover(move |s| s.bg(nav_hover))
                        .flex()
                        .items_center()
                        .gap(px(SPACE_4))
                        .cursor_pointer()
                        .occlude()
                        .text_size(px(TEXT_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(toggle_fg)
                        .child(icon_el(icon, 13., toggle_fg))
                        .child(label)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let _ = weak_toggle.update(cx, |app, cx| {
                                app.set_social_deck_expanded(next_expanded, cx);
                            });
                        }),
                );
            stage = stage.child(toggle);
        }

        let mut thumbs = h_flex()
            .w_full()
            .justify_center()
            .gap(px(SPACE_6))
            .flex_wrap();
        for (ix, slot) in slots.iter().enumerate() {
            let is_active = ix == active_ix;
            let r_inner = inner_border_radius(RADIUS_CHIP, if is_active { 2.0 } else { 1.0 });
            let weak_thumb = self.weak.clone();
            let mut tile = div()
                .id(("rp:social-thumb", ix))
                .relative()
                .w(px(48.))
                .h(px(36.))
                .rounded(px(RADIUS_CHIP))
                .bg(p.subtle)
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(is_active, |s| {
                    s.border_2()
                        .border_color(if active_focused { p.accent } else { p.text })
                })
                .when(!is_active, |s| {
                    s.border_1().border_color(p.divider).opacity(0.72).hover(|h| h.opacity(1.0))
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = weak_thumb.update(cx, |app, cx| {
                        app.apply_social_deck_nav(SocialDeckNav::Select(ix), count, cx);
                    });
                });
            match slot {
                SocialMediaSlot::Local { dest, .. } => {
                    // 底部 48×36 迷你缩略图只解码后台生成的 ≤128px 静态缓存图；
                    // 绝不把每个 slot 的完整原图解码塞进共享缓存，未就绪时给占位。
                    let source: ImageSource = match social_thumbs.get(dest) {
                        Some(path) if path.is_file() => ImageSource::from(path.clone()),
                        _ => crate::ui::animated_image::placeholder_image_source(),
                    };
                    tile = tile.child(
                        img(source)
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .rounded(px(r_inner)),
                    );
                    if social_slot_is_animated(&resolver, dest) {
                        tile = tile.child(thumb_live_badge());
                    }
                }
                SocialMediaSlot::Missing { .. } => {
                    tile = tile.child(icon_el(IconName::ImageOff, 14., p.text_tertiary));
                }
            }
            thumbs = thumbs.child(tile);
        }

        let footer: AnyElement = match active_slot {
            SocialMediaSlot::Local { dest, .. } => {
                let in_gallery = matches!(
                    adopt_state,
                    Some(crate::api::ArticleImageState::InGallery { .. })
                );
                let label = if adopt_pending {
                    crate::i18n::t("加入中…")
                } else {
                    crate::image_adopt::adopt_entry_label(adopt_state.as_ref())
                };
                let weak_adopt = self.weak.clone();
                let item_id_adopt = item_id.clone();
                let dest_adopt = dest.clone();
                let btn = div()
                    .id("rp:social-adopt-btn")
                    .px(px(10.))
                    .py(px(3.))
                    .rounded(px(RADIUS_PILL))
                    .border_1()
                    .border_color(if in_gallery { p.text_tertiary } else { p.divider })
                    .bg(if in_gallery { p.subtle } else { p.canvas })
                    .text_size(px(TEXT_CAPTION))
                    .text_color(if in_gallery { p.text } else { p.text_secondary })
                    .when(!adopt_pending, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(p.subtle).text_color(p.text))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let item_id = item_id_adopt.clone();
                                let dest = dest_adopt.clone();
                                let _ = weak_adopt.update(cx, |app, cx| {
                                    app.request_adopt_article_image(item_id, dest, cx);
                                    app.notify_reader_text_view(cx);
                                });
                            })
                    })
                    .child(label);
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_end()
                    .child(btn)
                    .into_any_element()
            }
            SocialMediaSlot::Missing { .. } => h_flex()
                .w_full()
                .items_center()
                .justify_end()
                .child(
                    div()
                        .id("rp:social-adopt-disabled")
                        .px(px(10.))
                        .py(px(3.))
                        .rounded(px(RADIUS_PILL))
                        .border_1()
                        .border_color(p.divider)
                        .bg(p.subtle)
                        .opacity(0.45)
                        .cursor_default()
                        .text_size(px(TEXT_CAPTION))
                        .text_color(p.text_tertiary)
                        .child(crate::image_adopt::adopt_entry_label(None)),
                )
                .into_any_element(),
        };

        v_flex()
            .w_full()
            .gap(px(SPACE_8))
            .py(px(SPACE_4))
            .child(stage)
            .child(thumbs)
            .child(footer)
            .into_any_element()
    }
}

impl AppView {
    /// 应用一次图集点击（左右切换 / 点选缩略图），并立即唤醒 `TextView` 重绘舞台。
    /// 实际切图会复位长图展开态并把正文滚回图集顶部，新图从顶部预览开始。
    pub(crate) fn apply_social_deck_nav(
        &mut self,
        nav: SocialDeckNav,
        count: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(clip) = &mut self.clip_reader else {
            return;
        };
        let before = clip.social_media_ix.min(count.saturating_sub(1));
        let after = nav.apply(clip, count);
        let switched = count > 0 && after != before;
        if switched {
            self.scroll_reader_to_social_deck_top(cx);
        }
        self.notify_reader_text_view(cx);
        cx.notify();
    }

    /// 展开/收起竖长图；收起时把正文滚回图集/图顶，避免停留在原全长底部。
    pub(crate) fn set_social_deck_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        let Some(clip) = &mut self.clip_reader else {
            return;
        };
        let scroll_top = clip.set_social_deck_expanded(expanded);
        if scroll_top {
            self.scroll_reader_to_social_deck_top(cx);
        }
        self.notify_reader_text_view(cx);
        cx.notify();
    }

    /// 把正文滚到领首社交图集块顶部（块内偏移 0），供收起与切图复位复用。
    fn scroll_reader_to_social_deck_top(&self, cx: &mut Context<Self>) {
        let Some(clip) = self.clip_reader.as_ref() else {
            return;
        };
        let Some(tv) = clip.tv_state.clone() else {
            return;
        };
        let deck_ix = social_deck_block_index(clip.item.as_ref());
        let list = tv.read(cx).list_state().clone();
        if deck_ix < list.item_count() {
            list.scroll_to(gpui_kit::ListOffset {
                item_ix: deck_ix,
                offset_in_item: px(0.),
            });
            list.remeasure_items(deck_ix..deck_ix + 1);
        }
    }
}
