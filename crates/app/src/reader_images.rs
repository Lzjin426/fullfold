//! 阅读区图片版位预留与来源解析。
//!
//! 纯净阅读的 Markdown 正文由 TextView 的虚拟列表按块实测高度排版。图片在
//! 解码完成前没有固有尺寸，块高会随每一批解码到的图片反复变化，长图多文的
//! 页面在阅读时整页跳动。这里把 `item.json` 记录的内联图片像素尺寸换算成
//! 固定显示版位（宽度不超过内容列宽、保持纵横比），通过 Markdown 行内扩展
//! 在图片解码前就先画出等高占位框；解码完成后图片只在框内出现，不再改变
//! 块高与滚动位置。
//!
//! 已知范围：只接管 `item.json` 的 `inline_images` 记录过的 `![…](html 目标)`；
//! 远程占位图、引用式图片、正文再引用的封面等没有尺寸记录的图片仍走
//! TextView 原生测量（解码后块高仍会变化）。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::base::InteractiveElementExt;
use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    markdown_ast,
};
use gpui_kit::*;

use crate::api::{InlineImage, Item};

/// 预留版位图片节点的扩展名。
pub(crate) const SIZED_IMAGE_NAME: &str = "fullfold-sized-image";

/// 正文图片点击回调（打开单图灯箱等）；插件层不感知 App 状态。
pub(crate) type ImageClickFn = Arc<dyn Fn(&str, &mut Window, &mut App) + Send + Sync>;

/// 图片是否可点击放大：本地静态与动图原件均可接管；远程图仍返回 `None`
/// （远程图即使带本地占位映射也不接管——点开占位图没有意义）。
pub(crate) fn clickable_image(
    handler: &Option<ImageClickFn>,
    resolver: &ReaderImageResolver,
    dest: &str,
) -> Option<ImageClickFn> {
    let handler = handler.as_ref()?;
    let remote = dest.contains("://") || dest.starts_with("//");
    let demo_asset = is_demo_asset_dest(dest);
    if remote && !demo_asset {
        return None;
    }
    match resolver.resolve(dest) {
        ResolvedImage::Local(_) => Some(handler.clone()),
        ResolvedImage::Raw(_) => demo_asset.then(|| handler.clone()),
    }
}

/// 演示版（wasm32）同源 `demo-assets/` 插图 URL 放行判定；桌面端永远为 false。
pub(crate) fn is_demo_asset_dest(dest: &str) -> bool {
    #[cfg(target_family = "wasm")]
    {
        crate::web_demo::is_demo_asset_url(dest)
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let _ = dest;
        false
    }
}

/// 点击图片目标解析为可加载路径：本地静态文件，或 wasm 演示版同源 URL。
/// 远程图即使命中了本地占位映射也返回 `None`（点开占位图没有意义）。
pub(crate) fn clickable_image_path(resolver: &ReaderImageResolver, dest: &str) -> Option<PathBuf> {
    let remote = dest.contains("://") || dest.starts_with("//");
    if remote && !is_demo_asset_dest(dest) {
        return None;
    }
    match resolver.resolve(dest) {
        ResolvedImage::Local(resolved) => {
            if let Some(original) = resolver.local_original_path(dest) {
                let ext = original
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("");
                let animated = matches!(
                    crate::animated_images::cached_animated_probe(&original)
                        .map(|probe| probe.state),
                    Some(crate::media_sniff::AnimationState::Animated(_))
                );
                if animated || crate::media_sniff::ext_is_always_animated(ext) {
                    return Some(original);
                }
            }
            Some(resolved)
        }
        ResolvedImage::Raw(raw) if is_demo_asset_dest(&raw) => Some(PathBuf::from(raw)),
        ResolvedImage::Raw(_) => None,
    }
}

/// 安全静态图源的选择结果：确认静态的本地副本/原件、远程地址或透明占位。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StaticSourceChoice {
    Local(PathBuf),
    Raw(String),
    Placeholder,
}

/// 解析安全静态图源的选择：本地只有确认静态才直连 `img`，动图/未知容器返回占位；
/// 远程/演示地址保持原样。供所有静态回退分支与单测共用。
pub(crate) fn static_source_choice(
    resolver: &ReaderImageResolver,
    dest: &str,
) -> StaticSourceChoice {
    match resolver.resolve(dest) {
        ResolvedImage::Local(path) => {
            if crate::animated_images::is_safe_static_original(&path) {
                StaticSourceChoice::Local(path)
            } else {
                StaticSourceChoice::Placeholder
            }
        }
        ResolvedImage::Raw(raw) => StaticSourceChoice::Raw(raw),
    }
}

/// 安全静态图源：确认静态的本地文件才直连 `img`，动图/未知容器返回透明占位源，
/// 远程/演示地址保持原样；供所有不走动图播放器的静态回退分支统一使用。
pub(crate) fn safe_static_source(resolver: &ReaderImageResolver, dest: &str) -> ImageSource {
    match static_source_choice(resolver, dest) {
        StaticSourceChoice::Local(path) => ImageSource::from(path),
        StaticSourceChoice::Raw(raw) => ImageSource::from(raw),
        StaticSourceChoice::Placeholder => {
            crate::ui::animated_image::placeholder_image_source()
        }
    }
}

/// 正文图片来源解析：预处理映射优先（动图首帧、超大静态图副本、远程占位图），
/// 本地路径经 percent-decode 与安全拼接后指向文章目录。与 GPUI 解耦，便于单测。
#[derive(Clone, Default)]
pub(crate) struct ReaderImageResolver {
    dir: Option<PathBuf>,
    overrides: HashMap<String, PathBuf>,
}

/// 解析结果：本地文件路径，或原样交给 GPUI 资源加载器的字符串。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResolvedImage {
    Local(PathBuf),
    Raw(String),
}

impl ReaderImageResolver {
    pub(crate) fn new(dir: Option<PathBuf>, overrides: HashMap<String, PathBuf>) -> Self {
        Self { dir, overrides }
    }

    pub(crate) fn resolve(&self, dest: &str) -> ResolvedImage {
        if let Some(static_frame) = self.overrides.get(dest) {
            return ResolvedImage::Local(static_frame.clone());
        }
        if dest.contains("://") {
            return ResolvedImage::Raw(dest.to_string());
        }
        match &self.dir {
            Some(dir) => match crate::reader_frames::safe_local_join(dir, dest) {
                Some(path) => ResolvedImage::Local(path),
                None => ResolvedImage::Raw(dest.to_string()),
            },
            None => ResolvedImage::Raw(dest.to_string()),
        }
    }

    /// 与旧版 `TextView::image_source` 闭包完全一致的来源选择。
    pub(crate) fn source(&self, dest: &str) -> ImageSource {
        match self.resolve(dest) {
            ResolvedImage::Local(path) => ImageSource::from(path),
            ResolvedImage::Raw(raw) => ImageSource::from(raw),
        }
    }

    /// 本地原件路径（跳过首帧/缩略图 override）；远程与越界目标返回 `None`。
    pub(crate) fn local_original_path(&self, dest: &str) -> Option<PathBuf> {
        let dest = dest.trim();
        if dest.is_empty() || dest.contains("://") || dest.starts_with("//") {
            return None;
        }
        let dir = self.dir.as_ref()?;
        crate::reader_frames::safe_local_join(dir, dest)
    }

    /// 预处理静态替代图（动图首帧 / 远程占位图 / 超大静态图副本）。
    pub(crate) fn static_override(&self, dest: &str) -> Option<PathBuf> {
        self.overrides.get(dest).cloned()
    }
}

/// 图片在正文里的固定版位：宽不超过 `content_w`，高度按原图纵横比换算。
/// 元数据缺失（0 宽高）或列宽未知时返回 `None`，交给 TextView 原生回退。
pub(crate) fn reserved_display_size(width: u32, height: u32, content_w: f32) -> Option<(f32, f32)> {
    if width == 0 || height == 0 || !content_w.is_finite() || content_w < 1.0 {
        return None;
    }
    let natural_w = width as f32;
    let display_w = natural_w.min(content_w).floor().max(1.0);
    let display_h = (display_w * height as f32 / natural_w).round().max(1.0);
    Some((display_w, display_h))
}

/// `item.json` 的内联图片尺寸表 → 图片目标 → 固定版位。
pub(crate) fn reserved_sizes(
    images: &[InlineImage],
    content_w: f32,
) -> HashMap<String, (f32, f32)> {
    let mut sizes = HashMap::new();
    for image in images {
        let dest = image.path.trim();
        if dest.is_empty() || sizes.contains_key(dest) {
            continue;
        }
        if let Some(size) = reserved_display_size(image.width, image.height, content_w) {
            sizes.insert(dest.to_string(), size);
        }
    }
    sizes
}

/// 构造文章完整的图片显示版位表（三重来源兜底，杜绝旧条目与首图漏尺寸）：
/// 1) `item.inline_images`；
/// 2) `(item.cover, item.width, item.height)`（首图在正文里以封面路径引用时）；
/// 3) 阅读器文件头探测与远程占位图兜底尺寸 `extra_dims`。
pub(crate) fn reserved_sizes_for_item(
    item: Option<&Item>,
    extra_dims: &HashMap<String, (u32, u32)>,
    content_w: f32,
) -> HashMap<String, (f32, f32)> {
    let mut sizes = match item {
        Some(item) => reserved_sizes(&item.inline_images, content_w),
        None => HashMap::new(),
    };
    if let Some(item) = item
        && let Some(cover) = item
            .cover
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
        && item.width > 0
        && item.height > 0
        && !sizes.contains_key(cover)
        && let Some(size) = reserved_display_size(item.width, item.height, content_w)
    {
        sizes.insert(cover.to_string(), size);
    }
    for (dest, &(width, height)) in extra_dims {
        let key = dest.trim();
        if key.is_empty() || sizes.contains_key(key) {
            continue;
        }
        if let Some(size) = reserved_display_size(width, height, content_w) {
            sizes.insert(key.to_string(), size);
        }
    }
    sizes
}

/// 一个被接管的内联图片：目标、固定版位与替代文本。
#[derive(Clone)]
struct SizedImage {
    dest: String,
    width: f32,
    height: f32,
    alt: String,
}

/// 从 Markdown AST 节点提取版位数据；只接管带尺寸记录的 `Node::Image`，
/// 其余图片（远程、旧条目、引用式）返回 `None` 走 TextView 原生路径。
fn sized_image_data(
    sizes: &HashMap<String, (f32, f32)>,
    node: &markdown_ast::Node,
) -> Option<SizedImage> {
    let markdown_ast::Node::Image(image) = node else {
        return None;
    };
    let dest = image.url.trim();
    let (width, height) = *sizes.get(dest)?;
    Some(SizedImage {
        dest: dest.to_string(),
        width,
        height,
        alt: image.alt.clone(),
    })
}

/// 把带尺寸记录的内联图片画成固定版位：图片解码完成前就是同尺寸空框，
/// 解码后仍占同一块区域，虚拟列表的块高不会变化。
pub(crate) struct SizedImagePlugin {
    sizes: HashMap<String, (f32, f32)>,
    resolver: ReaderImageResolver,
    on_click: Option<ImageClickFn>,
}

impl SizedImagePlugin {
    pub(crate) fn new(
        sizes: HashMap<String, (f32, f32)>,
        resolver: ReaderImageResolver,
        on_click: Option<ImageClickFn>,
    ) -> Self {
        Self {
            sizes,
            resolver,
            on_click,
        }
    }
}

impl MarkdownPlugin for SizedImagePlugin {
    fn name(&self) -> &str {
        SIZED_IMAGE_NAME
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let data = sized_image_data(&self.sizes, node)?;
        let source = cx.node_source(node)?;
        let alt = data.alt.clone();
        Some(
            MarkdownNode::new(SIZED_IMAGE_NAME, data)
                .text(alt)
                .markdown(source.to_string()),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        _context: &InlineRenderContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let data = node.data::<SizedImage>()?;
        let start = node.source_range().map(|range| range.start).unwrap_or(0);
        let radius = crate::palette::RADIUS_CARD;
        let inner_radius = crate::palette::inner_border_radius(radius, 0.0);
        let media: AnyElement = crate::ui::animated_image::animated_or_none(
            window,
            cx,
            &format!("inline:{start}:{}", data.dest),
            self.resolver.local_original_path(&data.dest),
            self.resolver.static_override(&data.dest),
            ObjectFit::Contain,
            radius,
            false,
        )
        .unwrap_or_else(|| {
            img(safe_static_source(&self.resolver, &data.dest))
                .size_full()
                .object_fit(ObjectFit::Contain)
                .rounded(px(inner_radius))
                .into_any_element()
        });
        let mut element = div()
            .id(ElementId::Name(format!("reader-inline-img:{start}").into()))
            .w(px(data.width))
            .h(px(data.height))
            .rounded(px(radius))
            .overflow_hidden()
            .child(media);
        if let Some(handler) = clickable_image(&self.on_click, &self.resolver, &data.dest) {
            let dest = data.dest.clone();
            // 拦下拖选冒泡，click 才能在 TextView 的内部元素上生效；`.id()` 不能省：
            // click 记账只在带全局 id 的交互元素上注册，无 id 元素收不到 click。
            element = element
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click({
                    let handler = handler.clone();
                    let dest = dest.clone();
                    move |_, window, cx| handler(&dest, window, cx)
                })
                .on_double_click(move |_, window, cx| handler(&dest, window, cx));
        }
        // 与原生图片的居中基线一致：图文同段时文字不沉到图片底线。
        Some(InlineElement::new(element.into_any_element()).with_baseline(px(data.height / 2.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inline(path: &str, width: u32, height: u32) -> InlineImage {
        InlineImage {
            path: path.to_string(),
            width,
            height,
        }
    }

    #[::core::prelude::v1::test]
    fn reserved_display_size_clamps_wide_images_and_keeps_aspect_ratio() {
        // 宽图按内容列宽截断，高度按原图纵横比换算（旧行为：解码前塌成行高，
        // 解码后突然撑到固有高度，块高与滚动位置都被改写）。
        assert_eq!(
            reserved_display_size(1600, 900, 700.0),
            Some((700.0, 394.0))
        );
        assert_eq!(
            reserved_display_size(1200, 800, 683.5),
            Some((683.0, 455.0))
        );
    }

    #[::core::prelude::v1::test]
    fn reserved_display_size_never_upscales_small_images() {
        assert_eq!(reserved_display_size(320, 200, 700.0), Some((320.0, 200.0)));
    }

    #[::core::prelude::v1::test]
    fn reserved_display_size_falls_back_without_metadata_or_column() {
        // 无尺寸记录（旧条目）与列宽未知时必须回退 TextView 原生测量。
        assert_eq!(reserved_display_size(0, 200, 700.0), None);
        assert_eq!(reserved_display_size(320, 0, 700.0), None);
        assert_eq!(reserved_display_size(320, 200, 0.0), None);
        assert_eq!(reserved_display_size(320, 200, f32::NAN), None);
    }

    #[::core::prelude::v1::test]
    fn reserved_sizes_cover_every_recorded_inline_image() {
        // 长图多文场景：60 张带尺寸图片全部拿到固定版位，
        // 解码前后块高一致，列表不再逐批重排。
        let images: Vec<_> = (0..60)
            .map(|ix| inline(&format!("files/inline/{ix:02}.jpg"), 1200, 800))
            .collect();
        let sizes = reserved_sizes(&images, 684.0);
        assert_eq!(sizes.len(), 60);
        assert!(sizes.values().all(|size| *size == (684.0, 456.0)));
    }

    #[::core::prelude::v1::test]
    fn reserved_sizes_skip_duplicates_and_missing_dimensions() {
        let images = vec![
            inline("files/inline/aa.jpg", 1600, 800),
            inline("files/inline/aa.jpg", 1600, 800),
            inline("files/inline/broken.jpg", 0, 0),
            inline("   ", 100, 100),
        ];
        let sizes = reserved_sizes(&images, 700.0);
        assert_eq!(sizes.len(), 1);
        assert_eq!(sizes["files/inline/aa.jpg"], (700.0, 350.0));
    }

    #[::core::prelude::v1::test]
    fn sized_plugin_claims_recorded_images_and_leaves_others_to_the_builtin() {
        let sizes = HashMap::from([("files/inline/aa.jpg".to_string(), (700.0, 350.0))]);
        let doc = markdown::to_mdast(
            "![截图](files/inline/aa.jpg)\n\n![远程](https://example.com/b.jpg)",
            &markdown::ParseOptions::default(),
        )
        .expect("parse markdown");
        let markdown_ast::Node::Root(root) = &doc else {
            panic!("expected root");
        };
        let markdown_ast::Node::Paragraph(first) = &root.children[0] else {
            panic!("expected paragraph");
        };
        let data = sized_image_data(&sizes, &first.children[0]).expect("recorded image is claimed");
        assert_eq!(data.dest, "files/inline/aa.jpg");
        assert_eq!((data.width, data.height), (700.0, 350.0));
        assert_eq!(data.alt, "截图");
        let markdown_ast::Node::Paragraph(second) = &root.children[1] else {
            panic!("expected paragraph");
        };
        assert!(
            sized_image_data(&sizes, &second.children[0]).is_none(),
            "没有尺寸记录的图片必须回退给 TextView 原生测量"
        );
    }

    #[::core::prelude::v1::test]
    fn recorded_sizes_cover_every_image_referenced_by_the_content() {
        // item.json 的 inline_images.path 与 content.md 引用的图片目标一一对应：
        // 全部引用都必须命中版位表，否则解码时仍会逐张撑高块。
        let markdown = concat!(
            "![a](files/inline/aa.jpg)\n\n",
            "![b](files/inline/bb.png \"标题\")\n\n",
            "段落文字 ![c](files/inline/cc.webp) 结尾\n",
        );
        let images = vec![
            inline("files/inline/aa.jpg", 1600, 900),
            inline("files/inline/bb.png", 640, 480),
            inline("files/inline/cc.webp", 900, 1600),
        ];
        let sizes = reserved_sizes(&images, 684.0);
        let mut refs = Vec::new();
        for event in pulldown_cmark::Parser::new(markdown) {
            if let pulldown_cmark::Event::Start(pulldown_cmark::Tag::Image { dest_url, .. }) = event
            {
                refs.push(dest_url.trim().to_string());
            }
        }
        assert_eq!(refs.len(), 3);
        for dest in &refs {
            assert!(
                sizes.contains_key(dest.as_str()),
                "正文引用的图片必须命中尺寸表: {dest}"
            );
        }
    }

    #[::core::prelude::v1::test]
    fn clickable_image_limits_to_local_static_files() {
        let handler: ImageClickFn = Arc::new(|_, _, _| {});
        let resolver = ReaderImageResolver::new(
            Some(PathBuf::from("C:/library/items/cap_a")),
            HashMap::from([
                (
                    "https://example.com/far.jpg".to_string(),
                    PathBuf::from("C:/cache/ph.jpg"),
                ),
                ("loop.gif".to_string(), PathBuf::from("C:/cache/frame.jpg")),
            ]),
        );
        let clickable =
            |dest: &str| clickable_image(&Some(handler.clone()), &resolver, dest).is_some();
        assert!(clickable("files/a.png"));
        assert!(clickable("loop.gif"), "动图原件可打开灯箱动态播放");
        assert!(
            !clickable("https://example.com/far.jpg"),
            "远程图即使有本地占位映射也不接管（避免灯箱打开占位图）"
        );
        assert!(!clickable("//cdn.example.com/x.png"));
        assert!(clickable_image(&None, &resolver, "files/a.png").is_none());
    }

    #[::core::prelude::v1::test]
    fn resolver_prefers_static_frames_then_local_files_then_raw_dest() {
        let dir = PathBuf::from("C:/library/items/cap_a");
        let resolver = ReaderImageResolver::new(
            Some(dir),
            HashMap::from([("loop.gif".to_string(), PathBuf::from("C:/cache/frame.jpg"))]),
        );
        assert_eq!(
            resolver.resolve("loop.gif"),
            ResolvedImage::Local(PathBuf::from("C:/cache/frame.jpg"))
        );
        assert_eq!(
            resolver.resolve("files/a%20b.jpg"),
            ResolvedImage::Local(PathBuf::from("C:/library/items/cap_a/files/a b.jpg"))
        );
        assert_eq!(
            resolver.resolve("../escape.jpg"),
            ResolvedImage::Raw("../escape.jpg".into())
        );
        assert_eq!(
            resolver.resolve("https://example.com/a.jpg"),
            ResolvedImage::Raw("https://example.com/a.jpg".into())
        );
    }
}
