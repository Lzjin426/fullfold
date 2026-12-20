//! 纯净阅读连续图片段落 → 图组网格排版。
//!
//! 只作用于显示层：按顶层 mdast 连续纯图片段落分组，首个段落渲染整组网格，
//! 后续段落渲染为零高度占位。源 Markdown / 字节偏移 / 高亮批注映射保持不变。

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use gpui_kit::component::text::{
    MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast,
};
use gpui_kit::*;
use gpui_kit::component::{h_flex, v_flex};

use crate::palette::{Palette, RADIUS_CARD, alpha_mul, inner_border_radius};
use crate::reader_images::ReaderImageResolver;
use crate::ui::animated_image::animated_or_none;
use crate::ui::metrics::{SPACE_4, SPACE_8, TEXT_CAPTION};

use super::image_resize::image_caption;
use super::logic::resolve_link_url;
use super::social::should_hide_social_body_image;

pub(crate) const IMAGE_GROUP_NAME: &str = "fullfold-image-group";
/// 图组内部间距（8px）与图片圆角（12px）。
pub(crate) const GROUP_GAP_PX: f32 = SPACE_8;
pub(crate) const GROUP_RADIUS_PX: f32 = RADIUS_CARD;
const DEFAULT_ASPECT: f32 = 0.75;
/// 三图布局右侧小格的最小高度，避免首图极宽时两小格被压成 1px。
pub(crate) const TRIPLE_MIN_SMALL_H: f32 = 64.0;

#[derive(Clone, Debug)]
pub(crate) enum GroupClaim {
    Run(Arc<GroupRun>),
}

#[derive(Clone, Debug)]
pub(crate) struct GroupRun {
    pub(crate) images: Vec<GroupImage>,
    pub(crate) markdown: String,
}

#[derive(Clone, Debug)]
pub(crate) struct GroupImage {
    pub(crate) dest: String,
    pub(crate) alt: String,
    pub(crate) title: Option<String>,
    pub(crate) link: Option<String>,
    pub(crate) offset: usize,
    pub(crate) end: usize,
}

/// 解析展示源串（后续连续图片已被隐藏注释替代），把首个纯图片段落登记为图组。
pub(crate) fn build_group_index(source: &str) -> HashMap<usize, GroupClaim> {
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(source, &options)
    }))
    .ok()
    .and_then(|result| result.ok());
    let Some(markdown_ast::Node::Root(root)) = parsed else {
        return HashMap::new();
    };
    let mut claims = HashMap::new();
    let nodes = &root.children;
    let mut i = 0usize;
    while i < nodes.len() {
        let markdown_ast::Node::Paragraph(paragraph) = &nodes[i] else {
            i += 1;
            continue;
        };
        let Some((image, link)) = super::image_resize::image_paragraph_image(paragraph) else {
            i += 1;
            continue;
        };
        let dest = image.url.trim();
        let Some(position) = nodes[i].position() else {
            i += 1;
            continue;
        };
        if dest.is_empty() {
            i += 1;
            continue;
        }
        let first = GroupImage {
            dest: dest.to_string(),
            alt: image.alt.clone(),
            title: image_caption(image.title.as_deref(), &image.alt),
            link,
            offset: position.start.offset,
            end: position.end.offset,
        };
        let mut images = vec![first];
        let mut markdown = source
            .get(position.start.offset..position.end.offset)
            .unwrap_or_default()
            .trim()
            .to_string();
        let mut j = i + 1;
        while j < nodes.len() {
            let markdown_ast::Node::Html(html) = &nodes[j] else {
                break;
            };
            let Some(meta) = super::hidden_blocks::parse_hidden_image_comment(&html.value) else {
                break;
            };
            let Some(hidden_pos) = nodes[j].position() else {
                break;
            };
            images.push(GroupImage {
                dest: meta.dest,
                alt: meta.alt,
                title: meta.title,
                link: meta.link,
                offset: hidden_pos.start.offset,
                end: hidden_pos.end.offset,
            });
            markdown.push_str("\n\n");
            markdown.push_str(&meta.raw);
            j += 1;
        }
        if images.len() >= 2 {
            let run = Arc::new(GroupRun { images, markdown });
            claims.insert(position.start.offset, GroupClaim::Run(run));
        }
        i = j.max(i + 1);
    }
    claims
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IndexKey {
    len: usize,
    offset: usize,
    sample: u64,
}

fn source_key(source: &str, offset: usize) -> IndexKey {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.len().hash(&mut hasher);
    let bytes = source.as_bytes();
    let take = bytes.len().min(64);
    bytes[..take].hash(&mut hasher);
    bytes[bytes.len() - take..].hash(&mut hasher);
    IndexKey {
        len: source.len(),
        offset,
        sample: hasher.finish(),
    }
}

struct IndexCache {
    key: IndexKey,
    claims: HashMap<usize, GroupClaim>,
}

/// 图组节点数据。
#[derive(Clone)]
enum GroupNodeData {
    Run(Arc<GroupRun>),
}

/// 纯几何布局：给定每张图纵横比与列宽，算出与规范一致的分格尺寸。
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum GroupLayout {
    Pair {
        cell_w: f32,
        cell_h: f32,
    },
    Triple {
        big_w: f32,
        big_h: f32,
        small_w: f32,
        small_h: f32,
    },
    Rows {
        cell_w: f32,
        rows: Vec<(f32, Vec<usize>)>,
    },
}

fn aspect_ratio(size: Option<(f32, f32)>) -> f32 {
    match size {
        Some((w, h)) if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 => h / w,
        _ => DEFAULT_ASPECT,
    }
}

pub(crate) fn height_at(width: f32, size: Option<(f32, f32)>) -> f32 {
    (width * aspect_ratio(size)).max(1.0)
}

pub(crate) fn layout_image_group(
    sizes: &[Option<(f32, f32)>],
    content_w: f32,
) -> Option<GroupLayout> {
    let width = if content_w.is_finite() && content_w >= 1.0 {
        content_w
    } else {
        1.0
    };
    let count = sizes.len();
    if count < 2 {
        return None;
    }
    let gap = GROUP_GAP_PX;
    match count {
        2 => {
            let cell_w = ((width - gap) / 2.0).max(1.0);
            let cell_h = height_at(cell_w, sizes[0]).max(height_at(cell_w, sizes[1]));
            Some(GroupLayout::Pair { cell_w, cell_h })
        }
        3 => {
            let big_w = ((width - gap) * 2.0 / 3.0).max(1.0);
            let small_w = (width - gap - big_w).max(1.0);
            let small_h =
                ((height_at(big_w, sizes[0]) - gap) / 2.0).max(TRIPLE_MIN_SMALL_H);
            let big_h = small_h * 2.0 + gap;
            Some(GroupLayout::Triple {
                big_w,
                big_h,
                small_w,
                small_h,
            })
        }
        _ => {
            let cell_w = ((width - gap) / 2.0).max(1.0);
            let mut rows = Vec::new();
            for chunk in sizes.chunks(2).enumerate() {
                let (row_ix, chunk) = chunk;
                let start = row_ix * 2;
                let mut row_h = height_at(cell_w, chunk[0]);
                if let Some(second) = chunk.get(1) {
                    row_h = row_h.max(height_at(cell_w, *second));
                }
                let indices = (start..start + chunk.len()).collect();
                rows.push((row_h, indices));
            }
            Some(GroupLayout::Rows { cell_w, rows })
        }
    }
}

/// 连续纯图片段落图组插件（注册在居中图片插件之前）。
pub(crate) struct ImageGroupPlugin {
    sizes: HashMap<String, (f32, f32)>,
    content_w: f32,
    resolver: crate::reader_images::ReaderImageResolver,
    base_url: Option<String>,
    on_click: Option<crate::reader_images::ImageClickFn>,
    weak: Option<WeakEntity<crate::AppView>>,
    show_captions: bool,
    cache: Mutex<Option<IndexCache>>,
}

impl ImageGroupPlugin {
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
            cache: Mutex::new(None),
        }
    }

    pub(crate) fn with_weak(mut self, weak: WeakEntity<crate::AppView>) -> Self {
        self.weak = Some(weak);
        self
    }

    pub(crate) fn with_captions(mut self, show: bool) -> Self {
        self.show_captions = show;
        self
    }

    fn claim_for(&self, source: &str, offset: usize, start: usize) -> Option<GroupClaim> {
        let key = IndexKey {
            offset,
            ..source_key(source, offset)
        };
        let mut guard = self.cache.lock().ok()?;
        let needs_rebuild = guard.as_ref().is_none_or(|cache| cache.key != key);
        if needs_rebuild {
            *guard = Some(IndexCache {
                key,
                claims: build_group_index(source),
            });
        }
        guard.as_ref()?.claims.get(&start).cloned()
    }
}

impl MarkdownPlugin for ImageGroupPlugin {
    fn name(&self) -> &str {
        IMAGE_GROUP_NAME
    }

    fn is_block(&self) -> bool {
        true
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let position = node.position()?;
        let start = position.start.offset;
        let GroupClaim::Run(run) = self.claim_for(cx.source(), cx.offset(), start)?;
        let text = run
            .images
            .iter()
            .map(|image| image.alt.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let markdown = run.markdown.clone();
        Some(
            MarkdownNode::new(IMAGE_GROUP_NAME, GroupNodeData::Run(run))
                .text(text)
                .markdown(markdown),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(GroupNodeData::Run(run)) = node.data::<GroupNodeData>() else {
            return div().into_any_element();
        };
        let mut palette = Palette::light();
        let mut focused_dest: Option<String> = None;
        if let Some(weak) = &self.weak {
            if let Some(entity) = weak.upgrade() {
                let app = entity.read(cx);
                palette = app.palette;
                if let Some(clip) = app.clip_reader.as_ref() {
                    if should_hide_social_body_image(clip, run.images[0].offset) {
                        return div().h(px(0.)).overflow_hidden().into_any_element();
                    }
                    focused_dest = clip.focused_image_dest.clone();
                }
            }
        }
        let visible: Vec<&GroupImage> = run.images.iter().collect();
        let resolved_sizes: Vec<Option<(f32, f32)>> = visible
            .iter()
            .map(|image| self.sizes.get(&image.dest).copied())
            .collect();
        let Some(layout) = layout_image_group(&resolved_sizes, self.content_w) else {
            return div().into_any_element();
        };

        let render_cell = |image: &GroupImage,
                           width: f32,
                           height: f32,
                           window: &mut Window,
                           cx: &mut App|
         -> AnyElement {
            let focused = focused_dest.as_deref() == Some(image.dest.as_str());
            let inner_radius =
                inner_border_radius(GROUP_RADIUS_PX, if focused { 2.0 } else { 0.0 });
            let source = self.resolver.local_original_path(&image.dest);
            let fallback = self.resolver.static_override(&image.dest);
            let media: AnyElement = animated_or_none(
                window,
                cx,
                &format!("group:{}:{}", image.offset, image.dest),
                source,
                fallback,
                ObjectFit::Cover,
                inner_radius,
                false,
            )
            .unwrap_or_else(|| {
                img(crate::reader_images::safe_static_source(
                    &self.resolver,
                    &image.dest,
                ))
                .size_full()
                .object_fit(ObjectFit::Cover)
                .rounded(px(inner_radius))
                .into_any_element()
            });
            let mut cell = div()
                .id(ElementId::Name(format!("reader-grp:{}", image.offset).into()))
                .w(px(width))
                .h(px(height))
                .flex_shrink_0()
                .rounded(px(GROUP_RADIUS_PX))
                .overflow_hidden()
                .bg(alpha_mul(palette.subtle, 0.7))
                .child(media);
            if focused {
                cell = cell.border_2().border_color(alpha_mul(palette.accent, 0.9));
            }
            if let Some(link) = image.link.as_deref() {
                if let Some(target) = resolve_link_url(link, self.base_url.as_deref()) {
                    cell = cell
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| cx.open_url(&target));
                }
            } else if let Some(handler) =
                crate::reader_images::clickable_image(&self.on_click, &self.resolver, &image.dest)
            {
                let dest = image.dest.clone();
                let handler = handler.clone();
                cell = cell
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| handler(&dest, window, cx));
            }
            let caption = if self.show_captions {
                image.title.clone()
            } else {
                None
            };
            let mut stack = v_flex().w(px(width)).flex_shrink_0().gap(px(SPACE_4)).child(cell);
            if let Some(title) = caption {
                stack = stack.child(
                    div()
                        .px(px(2.))
                        .text_size(px(TEXT_CAPTION))
                        .line_height(relative(1.4))
                        .text_color(alpha_mul(palette.text_tertiary, 0.95))
                        .child(title),
                );
            }
            stack.into_any_element()
        };

        let body: AnyElement = match layout {
            GroupLayout::Pair { cell_w, cell_h } => h_flex()
                .w_full()
                .gap(px(GROUP_GAP_PX))
                .items_start()
                .child(render_cell(visible[0], cell_w, cell_h, window, cx))
                .child(render_cell(visible[1], cell_w, cell_h, window, cx))
                .into_any_element(),
            GroupLayout::Triple {
                big_w,
                big_h,
                small_w,
                small_h,
            } => h_flex()
                .w_full()
                .gap(px(GROUP_GAP_PX))
                .items_start()
                .child(render_cell(visible[0], big_w, big_h, window, cx))
                .child(
                    v_flex()
                        .flex_shrink_0()
                        .gap(px(GROUP_GAP_PX))
                        .child(render_cell(visible[1], small_w, small_h, window, cx))
                        .child(render_cell(visible[2], small_w, small_h, window, cx)),
                )
                .into_any_element(),
            GroupLayout::Rows { cell_w, rows } => {
                let mut grid = v_flex().w_full().gap(px(GROUP_GAP_PX));
                for (row_h, indices) in rows {
                    let mut row = h_flex()
                        .w_full()
                        .gap(px(GROUP_GAP_PX))
                        .items_start();
                    for ix in indices {
                        if let Some(image) = visible.get(ix) {
                            row = row.child(render_cell(image, cell_w, row_h, window, cx));
                        }
                    }
                    grid = grid.child(row);
                }
                grid.into_any_element()
            }
        };

        v_flex()
            .w_full()
            .py(px(4.))
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui_reader_image_group_tests.rs"]
mod tests;
