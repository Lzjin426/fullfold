//! 纯净阅读正文图片：默认居中、悬停对称拖拽调宽与比例持久化。

use super::*;
use gpui_kit::base::InteractiveElementExt;
use gpui_kit::component::text::{MarkdownNode, MarkdownParseContext, MarkdownPlugin};

/// 居中图片块的扩展名。
pub(crate) const CENTER_IMAGE_NAME: &str = "fullfold-center-image";

/// 一次进行中的正文图片宽度拖拽（状态存在阅读器里，根层鼠标事件驱动）。
#[derive(Clone, Debug)]
pub(crate) struct ImageWidthDrag {
    pub item_id: ItemId,
    pub dest: String,
    pub corner: ImageCorner,
    pub start_x: f32,
    pub start_pct: u8,
    pub base_w: f32,
    pub current_pct: u8,
}

/// 松手后短暂保留的百分比轻提示。
#[derive(Clone, Debug)]
pub(crate) struct ImageWidthHint {
    pub item_id: ItemId,
    pub dest: String,
    pub pct: u8,
    pub until: web_time::Instant,
}

/// 松手后百分比提示淡出的时长（毫秒）。
pub(crate) const IMAGE_WIDTH_HINT_MS: u64 = 480;

/// 图片当前生效的宽度比例（%），旧文章没有记录时默认 100%。
pub(crate) fn image_width_pct_for(
    widths: &std::collections::BTreeMap<String, u8>,
    dest: &str,
) -> u8 {
    let raw = widths.get(dest.trim()).copied().unwrap_or(100);
    fullfold_core::config::typography::clamp_image_width_pct_u8(raw)
}

/// 按 100% 适配版位与当前比例换算显示尺寸（保持原始宽高比）。
pub(crate) fn scaled_image_display_size(
    base_w: f32,
    base_h: Option<f32>,
    pct: u8,
) -> (f32, Option<f32>) {
    let pct = fullfold_core::config::typography::clamp_image_width_pct_u8(pct) as f32;
    let width = (base_w * pct / 100.0).max(1.0);
    let height = base_h.map(|h| (h * pct / 100.0).max(1.0));
    (width, height)
}

/// 对称缩放：围绕图片中心线拖拽任一外圈折角，宽度变化量是鼠标位移的两倍，
/// 结果夹紧在 25%–100% 并取整到整数百分比。
pub(crate) fn drag_width_pct(start_pct: u8, corner: ImageCorner, dx: f32, base_w: f32) -> u8 {
    let start = fullfold_core::config::typography::clamp_image_width_pct_u8(start_pct);
    if !base_w.is_finite() || base_w <= 0.0 || !dx.is_finite() {
        return start;
    }
    let outward = if corner.is_left() { -dx } else { dx };
    let next = start as f32 + (2.0 * outward / base_w) * 100.0;
    fullfold_core::config::typography::clamp_image_width_pct(next.round() as i32)
}

/// 一个被接管为「居中块」的纯图片段落。
#[derive(Clone)]
pub(super) struct CenteredImage {
    pub(super) dest: String,
    pub(super) alt: String,
    pub(super) title: Option<String>,
    pub(super) width: Option<f32>,
    pub(super) height: Option<f32>,
    /// 图片外层包裹的链接（点击同正文链接，走系统浏览器）。
    pub(super) link: Option<String>,
    /// GitHub README 等来源提供的显式尺寸 / 链接关系元信息。
    pub(super) meta: Option<crate::reader_images::ImageMeta>,
}

/// 段落是否「只有一个图片」：允许空白文本节点，允许外面套一层链接。
/// 返回图片节点与链接地址；混合图文段落返回 `None`，保持 TextView 原生内联排版。
pub(super) fn image_paragraph_image<'a>(
    paragraph: &'a gpui_kit::component::text::markdown_ast::Paragraph,
) -> Option<(
    &'a gpui_kit::component::text::markdown_ast::Image,
    Option<String>,
)> {
    use gpui_kit::component::text::markdown_ast::Node;
    let meaningful = || {
        paragraph
            .children
            .iter()
            .filter(|child| !matches!(child, Node::Text(text) if text.value.trim().is_empty()))
    };
    let mut kids = meaningful();
    let first = kids.next()?;
    if kids.next().is_some() {
        return None;
    }
    let (image, link) = match first {
        Node::Image(image) => (image, None),
        Node::Link(link) => {
            let mut inner = link
                .children
                .iter()
                .filter(|child| !matches!(child, Node::Text(text) if text.value.trim().is_empty()));
            let Node::Image(image) = inner.next()? else {
                return None;
            };
            if inner.next().is_some() {
                return None;
            }
            (image, Some(link.url.clone()))
        }
        _ => return None,
    };
    // 行内标签载体（sup/sub/kbd/small 改写产物）不是正文图片，让给行内插件。
    if crate::ui::reader_inline_html::is_carrier_alt(&image.alt) {
        return None;
    }
    Some((image, link))
}

/// 判断图片 `alt` 是否属于无意义通用占位词（不渲染为灰字图注）。
pub(crate) fn is_generic_image_alt(alt: &str) -> bool {
    let trimmed = alt.trim();
    if trimmed.is_empty() {
        return true;
    }
    matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "article cover image" | "image" | "img" | "photo" | "picture" | "图像" | "图片" | "封面" | "视频封面"
    )
}

/// 图片图注裁决：显式 `title` 优先；缺省时仅当 `alt` 确有描述意义才显示。
pub(crate) fn image_caption(title: Option<&str>, alt: &str) -> Option<String> {
    if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
        return Some(t.to_string());
    }
    let a = alt.trim();
    (!is_generic_image_alt(a)).then(|| a.to_string())
}

pub(crate) fn centered_image_data(
    sizes: &HashMap<String, (f32, f32)>,
    node: &gpui_kit::component::text::markdown_ast::Node,
) -> Option<CenteredImage> {
    let gpui_kit::component::text::markdown_ast::Node::Paragraph(paragraph) = node else {
        return None;
    };
    let (image, link) = image_paragraph_image(paragraph)?;
    let dest = image.url.trim().to_string();
    if dest.is_empty() {
        return None;
    }
    let (alt, meta) = crate::reader_images::split_image_alt(&image.alt);
    let (width, height) = sizes.get(&dest).map_or((None, None), |&(w, h)| (Some(w), Some(h)));
    // 紧凑外链徽章不显示无意义 alt 图注；正文图（含 GitHub 描述性 alt）保留原图注。
    let badge = meta.as_ref().is_some_and(|m| m.linked && crate::reader_images::is_compact_image(m, width.zip(height)));
    let title = (!badge).then(|| image_caption(image.title.as_deref(), &alt)).flatten();
    Some(CenteredImage {
        dest,
        alt,
        title,
        width,
        height,
        link,
        meta,
    })
}

/// 可交互图片的稳定元素 id：click 记账只在带全局 id 的交互元素上注册，
/// 无 id 的 img 收得到 mouse_down 但永远收不到 click。源文档字节偏移跨重建稳定。
pub(super) fn interactive_image_id(prefix: &str, node: &MarkdownNode) -> ElementId {
    let start = node.source_range().map(|range| range.start).unwrap_or(0);
    ElementId::Name(format!("{prefix}:{start}").into())
}

/// 纯图片段落改画成整行居中块（含图注）；链接包裹的图片保留原跳转行为，
/// 未包链接的本地静态图与动图点击打开单图灯箱，动图在灯箱/正文走有界播放。
/// 传入 `weak` 时启用悬停对称拖拽调宽、宽度百分比持久化与右键恢复默认。
pub(crate) struct CenteredImagePlugin {
    sizes: HashMap<String, (f32, f32)>,
    content_w: f32,
    resolver: crate::reader_images::ReaderImageResolver,
    base_url: Option<String>,
    on_click: Option<crate::reader_images::ImageClickFn>,
    weak: Option<WeakEntity<AppView>>,
    show_captions: bool,
}

impl CenteredImagePlugin {
    pub(crate) fn new(
        sizes: HashMap<String, (f32, f32)>,
        content_w: f32,
        resolver: crate::reader_images::ReaderImageResolver,
        base_url: Option<String>,
        on_click: Option<crate::reader_images::ImageClickFn>,
    ) -> Self {
        Self {
            sizes,
            content_w,
            resolver,
            base_url,
            on_click,
            weak: None,
            show_captions: true,
        }
    }
    /// 阅读偏好「显示插图说明」：关闭后不绘制图注，图片本体与宽度拖拽不受影响。
    pub(crate) fn with_captions(mut self, show: bool) -> Self {
        self.show_captions = show;
        self
    }
    /// 绑定 AppView，启用图片宽度拖拽与持久化（覆盖层阅读器保持纯居中）。
    pub(crate) fn with_weak(mut self, weak: WeakEntity<AppView>) -> Self {
        self.weak = Some(weak);
        self
    }
}

impl MarkdownPlugin for CenteredImagePlugin {
    fn name(&self) -> &str {
        CENTER_IMAGE_NAME
    }
    fn is_block(&self) -> bool {
        true
    }

    fn parse(
        &self,
        node: &gpui_kit::component::text::markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let data = centered_image_data(&self.sizes, node)?;
        let source = cx.node_source(node)?;
        Some(
            MarkdownNode::new(CENTER_IMAGE_NAME, data)
                .text(source.to_string())
                .markdown(source.to_string()),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(data) = node.data::<CenteredImage>() else {
            return div().into_any_element();
        };
        let start = node.source_range().map(|range| range.start).unwrap_or(0);
        // 实时读取当前文章的宽度比例 / 拖拽状态，拖拽期间无需重建 TextView 扩展。
        let mut palette = crate::palette::Palette::light();
        let mut item_id: Option<ItemId> = None;
        let mut pct = 100u8;
        let mut dragging_pct: Option<u8> = None;
        let mut drag_corner: Option<ImageCorner> = None;
        let mut image_hovered = false;
        let mut hovered_corner: Option<ImageCorner> = None;
        let mut hint_badge: Option<(u8, f32)> = None;
        let mut focused_image = false;
        if let Some(weak) = &self.weak {
            if let Some(entity) = weak.upgrade() {
                let app = entity.read(cx);
                palette = app.palette;
                if let Some(clip) = app.clip_reader.as_ref() {
                    if super::social::should_hide_social_body_image(clip, start) {
                        return div().h(px(0.)).overflow_hidden().into_any_element();
                    }
                    if let Some(item) = clip.item.as_ref() {
                        pct = image_width_pct_for(&item.image_widths, &data.dest);
                        let dragging = clip
                            .image_width_drag
                            .as_ref()
                            .filter(|d| d.item_id == item.id && d.dest == data.dest);
                        if let Some(d) = dragging {
                            dragging_pct = Some(d.current_pct);
                            drag_corner = Some(d.corner);
                        }
                        let hover_key = (item.id.clone(), start);
                        if clip.image_hover_target.as_ref() == Some(&hover_key) {
                            if clip.image_hover_corner.is_some() {
                                hovered_corner = clip.image_hover_corner;
                            } else {
                                image_hovered = true;
                            }
                        }
                        let now = web_time::Instant::now();
                        if let Some(hint) = clip
                            .image_width_hint
                            .as_ref()
                            .filter(|h| h.item_id == item.id && h.dest == data.dest)
                        {
                            let remain = hint.until.saturating_duration_since(now).as_secs_f32();
                            if remain > 0.0 {
                                let opacity = (remain / (IMAGE_WIDTH_HINT_MS as f32 / 1000.0))
                                    .clamp(0.0, 1.0);
                                hint_badge = Some((hint.pct, opacity));
                            }
                        }
                        focused_image =
                            clip.focused_image_dest.as_deref() == Some(data.dest.as_str());
                        item_id = Some(item.id.clone());
                    } else {
                        pct = 100;
                    }
                }
            }
        }

        let col_w = (self.content_w.is_finite() && self.content_w >= 1.0).then_some(self.content_w);
        let full_w = col_w.map_or(1.0, |w| (w - 2.0 * CORNER_STAGE_PAD).max(1.0));
        // 显式尺寸/自然尺寸优先，只有完全无尺寸记录的大图才回退满列；徽章保持紧凑。
        let target = crate::reader_images::image_target_size(
            data.meta.as_ref(), data.width.zip(data.height), self.content_w,
        );
        let (base_w, base_h) = match target {
            Some((w, h)) => {
                let bw = col_w.map_or(w.max(1.0), |col| w.min(full_w).max(1.0));
                (bw, h.map(|h| h * bw / w.max(1.0)))
            }
            None => (full_w, None),
        };
        let shown_pct = dragging_pct.unwrap_or(pct);
        let (display_w, display_h) = scaled_image_display_size(base_w, base_h, shown_pct);
        let radius = crate::palette::RADIUS_CARD;
        let inner_radius = crate::palette::inner_border_radius(radius, 0.0);
        let animated = crate::ui::animated_image::animated_or_none(
            window,
            cx,
            &format!("center:{start}:{}", data.dest),
            self.resolver.local_original_path(&data.dest),
            self.resolver.static_override(&data.dest),
            ObjectFit::Contain,
            radius,
            false,
        );
        let safe_static = || {
            img(crate::reader_images::safe_static_source(&self.resolver, &data.dest))
        };
        let media: AnyElement = if let Some(animated) = animated {
            animated
        } else if display_h.is_some() {
            safe_static()
                .size_full().object_fit(ObjectFit::Contain)
                .rounded(px(inner_radius)).into_any_element()
        } else if self.content_w.is_finite() && self.content_w >= 1.0 {
            // 极端无尺寸兜底：给绝对宽度（height=Auto），让 GPUI 在 request_layout 按
            // 安全静态源反算高度（动图/未知容器已由安全图源替换为透明占位）。
            safe_static()
                .object_fit(ObjectFit::Contain)
                .w(px(display_w))
                .max_w(relative(1.))
                .rounded(px(inner_radius))
                .into_any_element()
        } else {
            safe_static()
                .object_fit(ObjectFit::Contain)
                .max_w(relative(1.))
                .max_h(px(480.))
                .rounded(px(inner_radius))
                .into_any_element()
        };
        let build_image = || {
            div().w(px(display_w))
                .when_some(display_h, |d, height| d.h(px(height)))
                .rounded(px(radius)).overflow_hidden()
                .flex().items_center().justify_center().child(media)
        };
        let image: AnyElement = if let Some(link) = data.link.as_deref() {
            if let Some(target) = resolve_link_url(link, self.base_url.as_deref()) {
                // 与灯箱分支同样拦下拖选冒泡，图链点击才收得到。
                build_image()
                    .id(interactive_image_id("reader-img", node))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        #[cfg(feature = "devtools")]
                        if crate::devtools::intercept_open_url(&target) {
                            return;
                        }
                        cx.open_url(&target)
                    })
                    .into_any_element()
            } else {
                build_image().into_any_element()
            }
        } else if let Some(handler) =
            crate::reader_images::clickable_image(&self.on_click, &self.resolver, &data.dest)
        {
            let dest = data.dest.clone();
            // TextView 用 mouse_down 启动拖选：不拦冒泡则 click 永远收不到（gpui-base 自带用例同款写法）。
            // `.id()` 不能省：click 记账只在带全局 id 的交互元素上注册，
            // 无 id 元素收得到 mouse_down 但永远收不到 click。
            build_image()
                .id(interactive_image_id("reader-img", node))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click({
                    let handler = handler.clone();
                    let dest = dest.clone();
                    move |_, window, cx| handler(&dest, window, cx)
                })
                .on_double_click(move |_, window, cx| handler(&dest, window, cx))
                .into_any_element()
        } else {
            build_image().into_any_element()
        };

        let mut frame = div()
            .id(ElementId::Name(format!("reader-img-frame:{start}").into()))
            .relative()
            .w(px(display_w))
            .when_some(display_h, |d, height| d.h(px(height)))
            .child(image);

        if let (Some(weak), Some(item_id)) = (&self.weak, item_id) {
            let is_dragging = dragging_pct.is_some();
            let corners_visible = is_dragging || image_hovered || hovered_corner.is_some();
            let corners_active = is_dragging || hovered_corner.is_some();
            let stroke = corner_handle_color(palette.is_dark, corners_active);
            frame = frame.when_some(drag_corner, |d, corner| d.cursor(corner.cursor_style()));
            // 悬停图片画面：四角折角轻浮现，折角保持克制低不透明度。
            let weak_hover = weak.clone();
            let item_hover = item_id.clone();
            frame = frame.on_hover(move |hovered: &bool, _, cx| {
                let _ = weak_hover.update(cx, |app: &mut AppView, cx| {
                    let changed = if let Some(clip) = &mut app.clip_reader {
                        let key = (item_hover.clone(), start);
                        if *hovered {
                            let changed = clip.image_hover_target.as_ref() != Some(&key)
                                || clip.image_hover_corner.is_some();
                            clip.image_hover_target = Some(key);
                            clip.image_hover_corner = None;
                            changed
                        } else if clip.image_hover_target.as_ref() == Some(&key)
                            && clip.image_hover_corner.is_none()
                        {
                            clip.image_hover_target = None;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if changed { app.notify_reader_text_view(cx); cx.notify(); }
                });
            });
            // 图片外圈四角透明 L 形折角：只在外侧拖拽，移入折角或拖拽中整体提亮。
            for corner in ImageCorner::ALL {
                let weak = weak.clone();
                let item_id = item_id.clone();
                let dest = data.dest.clone();
                let bars = corner_bars(corner);
                let item_hover = item_id.clone();
                let weak_hover = weak.clone();
                let item_left = item_id.clone();
                let dest_left = dest.clone();
                let weak_left = weak.clone();
                let item_menu = item_id.clone();
                let dest_menu = dest.clone();
                let handle = div()
                    .id(ElementId::Name(
                        format!("reader-img-corner:{}:{item_id}:{start}", corner.tag()).into(),
                    ))
                    .absolute()
                    .w(px(CORNER_HANDLE_SIZE))
                    .h(px(CORNER_HANDLE_SIZE))
                    .when(corner.is_left(), |d| d.left(px(-CORNER_HANDLE_OFFSET)))
                    .when(!corner.is_left(), |d| d.right(px(-CORNER_HANDLE_OFFSET)))
                    .when(corner.is_top(), |d| d.top(px(-CORNER_HANDLE_OFFSET)))
                    .when(!corner.is_top(), |d| d.bottom(px(-CORNER_HANDLE_OFFSET)))
                    .cursor(corner.cursor_style())
                    .on_hover(move |hovered: &bool, _, cx| {
                        let _ = weak_hover.update(cx, |app: &mut AppView, cx| {
                            let changed = if let Some(clip) = &mut app.clip_reader {
                                let key = (item_hover.clone(), start);
                                if *hovered {
                                    let changed = clip.image_hover_target.as_ref() != Some(&key)
                                        || clip.image_hover_corner != Some(corner);
                                    clip.image_hover_target = Some(key);
                                    clip.image_hover_corner = Some(corner);
                                    changed
                                } else if clip.image_hover_target.as_ref() == Some(&key)
                                    && clip.image_hover_corner == Some(corner)
                                {
                                    clip.image_hover_target = None;
                                    clip.image_hover_corner = None;
                                    true
                                } else {
                                    false
                                }
                            } else {
                                false
                            };
                            if changed { app.notify_reader_text_view(cx); cx.notify(); }
                        });
                    })
                    .child(
                        div()
                            .absolute()
                            .size_full()
                            .opacity(if corners_visible { 1.0 } else { 0.0 })
                            .child(
                                div()
                                    .absolute()
                                    .left(px(bars[0].0))
                                    .top(px(bars[0].1))
                                    .w(px(bars[0].2))
                                    .h(px(bars[0].3))
                                    .rounded(px(1.))
                                    .bg(stroke),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left(px(bars[1].0))
                                    .top(px(bars[1].1))
                                    .w(px(bars[1].2))
                                    .h(px(bars[1].3))
                                    .rounded(px(1.))
                                    .bg(stroke),
                            ),
                    )
                    .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let weak = weak_left.clone();
                        let item_id = item_left.clone();
                        let dest = dest_left.clone();
                        let _ = weak.update(cx, |app: &mut AppView, cx| {
                            if ev.click_count >= 2 {
                                app.reset_reader_image_width(&item_id, &dest, cx);
                            } else {
                                app.begin_image_width_drag(
                                    &item_id,
                                    &dest,
                                    corner,
                                    ev.position.x.as_f32(),
                                    base_w,
                                    cx,
                                );
                            }
                        });
                    })
                    .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                        cx.stop_propagation();
                        let weak = weak.clone();
                        let item_id = item_menu.clone();
                        let dest = dest_menu.clone();
                        let _ = weak.update(cx, |app: &mut AppView, cx| {
                            app.show_context_menu(crate::ContextMenu {
                                kind: crate::ContextMenuKind::ReaderImageWidth { item_id, dest },
                                pos: ev.position,
                            });
                            cx.notify();
                        });
                    });
                // 不在 click 上 stop_propagation：对称缩放时松手点仍可能在跟随移动的折角上，
                // 若吞掉 MouseUp 冒泡，根层收尾不到会卡在拖拽态且宽度不落盘。
                frame = frame.child(handle);
            }
            // 右键图片本体同样可「恢复默认宽度」；拖动期间百分比胶囊覆盖层由根状态驱动。
            let weak_menu = weak.clone();
            let item_id_menu = item_id.clone();
            let dest_menu = data.dest.clone();
            frame = frame.on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                cx.stop_propagation();
                let weak = weak_menu.clone();
                let item_id = item_id_menu.clone();
                let dest = dest_menu.clone();
                let _ = weak.update(cx, |app: &mut AppView, cx| {
                    app.show_context_menu(crate::ContextMenu {
                        kind: crate::ContextMenuKind::ReaderImageWidth { item_id, dest },
                        pos: ev.position,
                    });
                    cx.notify();
                });
            });
            if let Some((badge_pct, opacity)) =
                dragging_pct.map(|p| (p, 1.0)).or_else(|| hint_badge)
            {
                frame = frame.child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .left(px(0.))
                        .right(px(0.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(7.))
                                .py(px(2.5))
                                .rounded(px(6.))
                                .bg(alpha_mul(palette.text, 0.82))
                                .text_color(palette.canvas)
                                .text_size(px(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .opacity(opacity)
                                .child(format!("{badge_pct}%")),
                        ),
                );
            }
        }

        if focused_image {
            // 从图库跳回原文的定位强调：外圈淡蓝描边，不改变图片布局尺寸。
            frame = frame.child(
                div()
                    .absolute()
                    .inset(px(-4.))
                    .rounded(px(10.))
                    .border_2()
                    .border_color(alpha_mul(palette.accent, 0.9)),
            );
        }
        // 外圈舞台：四周留出折角折线与热区，绝不溢出内容列制造裁切或横向滚动。
        let stage = div()
            .relative()
            .w(px(display_w + 2.0 * CORNER_STAGE_PAD))
            .when_some(display_h, |d, height| {
                d.h(px(height + 2.0 * CORNER_STAGE_PAD))
            })
            .flex()
            .items_center()
            .justify_center()
            .child(frame);
        let mut block = v_flex()
            .w_full()
            .items_center()
            .justify_center()
            .py(px(4.))
            .child(stage);
        if self.show_captions
            && let Some(title) = &data.title
        {
            block = block.child(
                div()
                    .mt(px(8.))
                    .max_w(relative(1.))
                    .text_size(px(crate::ui::metrics::TEXT_CAPTION))
                    .line_height(relative(1.5))
                    .text_align(TextAlign::Center)
                    .text_color(palette.text_tertiary)
                    .child(title.clone()),
            );
        }
        block.into_any_element()
    }
}

impl AppView {
    /// 按下外圈折角：记录起点比例、列宽基准与起始指针位置。
    pub(crate) fn begin_image_width_drag(
        &mut self,
        item_id: &str,
        dest: &str,
        corner: ImageCorner,
        start_x: f32,
        base_w: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(clip) = &mut self.clip_reader else {
            return;
        };
        let Some(item) = clip.item.as_ref() else {
            return;
        };
        if item.id != item_id {
            return;
        }
        let pct = image_width_pct_for(&item.image_widths, dest);
        clip.image_width_drag = Some(ImageWidthDrag {
            item_id: item.id.clone(),
            dest: dest.to_string(),
            corner,
            start_x,
            start_pct: pct,
            base_w,
            current_pct: pct,
        });
        clip.image_width_hint = None;
        cx.notify();
    }
    /// 根层鼠标移动：驱动当前图片对称缩放并即时预览。
    pub(crate) fn update_image_width_drag(&mut self, x: f32, cx: &mut Context<Self>) -> bool {
        let Some(clip) = &mut self.clip_reader else {
            return false;
        };
        let Some(drag) = clip.image_width_drag.clone() else {
            return false;
        };
        let Some(item) = clip.item.as_mut() else {
            clip.image_width_drag = None;
            return false;
        };
        if item.id != drag.item_id {
            clip.image_width_drag = None;
            return false;
        }
        let next = drag_width_pct(drag.start_pct, drag.corner, x - drag.start_x, drag.base_w);
        if next == drag.current_pct {
            return true;
        }
        if next >= fullfold_core::config::typography::IMAGE_WIDTH_PCT_MAX {
            item.image_widths.remove(&drag.dest);
        } else {
            item.image_widths.insert(drag.dest.clone(), next);
        }
        if let Some(active) = clip.image_width_drag.as_mut() {
            active.current_pct = next;
        }
        cx.notify();
        true
    }

    /// 根层鼠标松开：结束拖拽并实时持久化当前宽度比例，再显示短暂淡出提示。
    pub(crate) fn finish_image_width_drag(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(clip) = &mut self.clip_reader else {
            return false;
        };
        let Some(drag) = clip.image_width_drag.take() else {
            return false;
        };
        let mut persist: Option<(String, std::collections::BTreeMap<String, u8>)> = None;
        if let Some(item) = clip.item.as_ref().filter(|it| it.id == drag.item_id) {
            if drag.current_pct != drag.start_pct {
                clip.image_width_hint = Some(ImageWidthHint {
                    item_id: item.id.clone(),
                    dest: drag.dest.clone(),
                    pct: drag.current_pct,
                    until: web_time::Instant::now()
                        + std::time::Duration::from_millis(IMAGE_WIDTH_HINT_MS),
                });
                persist = Some((item.id.clone(), item.image_widths.clone()));
            }
        }
        if let Some((id, map)) = persist {
            self.bg.send(Job::Patch {
                id,
                patch: Patch {
                    image_widths: Some(map),
                    ..Default::default()
                },
            });
        }
        cx.notify();
        true
    }

    /// 双击拖拽柄 / 右键菜单：一键恢复该图片默认 100% 宽度并落盘。
    pub(crate) fn reset_reader_image_width(
        &mut self,
        item_id: &str,
        dest: &str,
        cx: &mut Context<Self>,
    ) {
        let persist = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            let Some(item) = clip.item.as_mut().filter(|it| it.id == item_id) else {
                return;
            };
            let removed = clear_image_width_pct(&mut item.image_widths, dest);
            if clip
                .image_width_drag
                .as_ref()
                .is_some_and(|d| d.item_id == item_id && d.dest == dest)
            {
                clip.image_width_drag = None;
            }
            if removed {
                clip.image_width_hint = Some(ImageWidthHint {
                    item_id: item.id.clone(),
                    dest: dest.to_string(),
                    pct: 100,
                    until: web_time::Instant::now()
                        + std::time::Duration::from_millis(IMAGE_WIDTH_HINT_MS),
                });
            }
            removed.then(|| (item.id.clone(), item.image_widths.clone()))
        };
        if let Some((id, map)) = persist {
            self.bg.send(Job::Patch {
                id,
                patch: Patch {
                    image_widths: Some(map),
                    ..Default::default()
                },
            });
            cx.notify();
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui_reader_image_resize_tests.rs"]
mod tests;
