//! Reader text, image, and highlight helpers.

use super::*;

pub(super) fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 阅读顶栏右侧实际渲染的图标按钮（从左到右）；tooltip 槽位据此动态倒序计算。
/// 「纯净阅读 / 网页快照」是带文字的分段控件，不参与图标槽位；
/// 「在浏览器打开原网页」已收进「更多」。页内查找只在纯净阅读时渲染。
pub(super) fn visible_reader_tools(is_article: bool, find_visible: bool) -> Vec<&'static str> {
    let mut tools = Vec::with_capacity(6);
    if is_article {
        if find_visible {
            tools.push("rp:find");
        }
        tools.push("rp:typo");
        tools.push("rp:anno");
    }
    tools.push("rp:archive");
    tools.push("rp:more");
    tools.push("rp:inspector");
    tools
}

/// 阅读区大图页选图：动图永远走静态缩略图，静态图优先原图。
pub(crate) fn preferred_reader_image(
    ext: &str,
    original: Option<PathBuf>,
    thumb_1024: Option<PathBuf>,
    thumb_512: Option<PathBuf>,
) -> Option<PathBuf> {
    if crate::is_animated_ext(ext) {
        thumb_1024.or(thumb_512)
    } else {
        original.or(thumb_1024).or(thumb_512)
    }
}

pub(super) fn resolve_link_url(href: &str, base: Option<&str>) -> Option<String> {
    let raw = href.trim();
    if raw.is_empty() || raw.starts_with('#') {
        return None;
    }
    if raw.starts_with("http://") || raw.starts_with("https://") || raw.starts_with("mailto:") {
        return Some(raw.to_string());
    }
    let base = base?.trim();
    if let Some(rest) = raw.strip_prefix("//") {
        let scheme = base.split_once("://").map(|(s, _)| s).unwrap_or("https");
        return Some(format!("{scheme}://{rest}"));
    }
    if raw.starts_with('/') {
        let (scheme, after) = base.split_once("://")?;
        let origin = after.split('/').next()?;
        return Some(format!("{scheme}://{origin}{raw}"));
    }
    let base_dir = base.rsplit_once('/').map(|(d, _)| d).unwrap_or(base);
    Some(format!("{base_dir}/{raw}"))
}

/// TextView 的 Markdown 解析提交判定：只有渲染源与正文一致时，源区间偏移才可用。
pub(super) fn highlight_resync_ready(pending: bool, rendered_source: &str, markdown: &str) -> bool {
    pending && !markdown.is_empty() && rendered_source == markdown
}

/// 在渲染文本里找查询词：整串优先，其次逐个分词；ASCII 大小写不敏感。
/// 返回渲染串坐标系（reveal_range 用的坐标系）的字节区间。
pub(super) fn find_text_range(hay: &str, query: &str) -> Option<std::ops::Range<usize>> {
    let query = query.trim();
    if query.is_empty() || hay.is_empty() {
        return None;
    }
    let lower = hay.to_lowercase();
    let lower_ok = lower.len() == hay.len();
    let candidates = std::iter::once(query).chain(query.split_whitespace());
    for cand in candidates {
        if cand.is_empty() {
            continue;
        }
        if let Some(pos) = hay.find(cand) {
            return Some(pos..pos + cand.len());
        }
        let cand_lower = cand.to_lowercase();
        if lower_ok && cand_lower.len() == cand.len() {
            if let Some(pos) = lower.find(&cand_lower) {
                return Some(pos..pos + cand.len());
            }
        }
    }
    None
}

pub(super) fn resolve_highlight_source_range(markdown: &str, hl: &Highlight) -> Option<std::ops::Range<usize>> {
    if hl.start < hl.end
        && hl.end <= markdown.len()
        && markdown.is_char_boundary(hl.start)
        && markdown.is_char_boundary(hl.end)
    {
        let slice = &markdown[hl.start..hl.end];
        if hl.quote.is_empty() || slice == hl.quote || slice.contains(&hl.quote) {
            return Some(hl.start..hl.end);
        }
    }
    if !hl.quote.is_empty() {
        if let Some(pos) = markdown.find(&hl.quote) {
            return Some(pos..pos + hl.quote.len());
        }
    }
    if hl.start < hl.end
        && hl.end <= markdown.len()
        && markdown.is_char_boundary(hl.start)
        && markdown.is_char_boundary(hl.end)
    {
        return Some(hl.start..hl.end);
    }
    None
}

// ---------- 阅读字体预设 ----------

/// 阅读字体预设（设置值, 排版浮层标签）；`system` 使用应用默认字体，不强行指定字族。
pub(crate) const READER_FONT_PRESETS: [(&str, &str); 4] = [
    ("system", "黑体"),
    ("serif", "宋体"),
    ("kai", "楷体"),
    ("round", "圆体"),
];

/// 各预设在各平台上的候选字族：按顺序取第一个真正安装的；全都缺省时静默回退默认字体。
/// Windows 中文环境的字体族名会被 DirectWrite 本地化（“宋体/楷体/幼圆”），
/// 因此英文族名与本地化族名都要列上。
pub(super) fn font_candidates(preset: &str) -> &'static [&'static str] {
    crate::platform::caps::reader_font_candidates(preset)
}

static AVAILABLE_FONTS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// 进程内缓存一次平台字体族清单：字体安装表在运行期不变，枚举本身较慢。
pub(super) fn available_fonts(cx: &App) -> &'static [String] {
    AVAILABLE_FONTS.get_or_init(|| cx.text_system().all_font_names())
}

/// 预设命中的首选已安装字族；找不到返回 `None`（调用方不设置字族，即静默回退默认）。
pub(crate) fn resolve_reader_font(preset: &str, available: &[String]) -> Option<SharedString> {
    font_candidates(preset).iter().find_map(|candidate| {
        available
            .iter()
            .find(|name| name.eq_ignore_ascii_case(candidate))
            .map(|name| SharedString::from(name.clone()))
    })
}

// ---------- 首行缩进与行内 HTML 改写（渲染层） ----------

/// 展示层编辑：把原文改写成展示串（首行缩进、sup/sub/kbd/small 载体化），
/// 原文（`clip.markdown`）与磁盘上的 content.md 一字不改；渲染/划词偏移经本表互换。
///
/// - 首行缩进：给每个正文段首插入 `U+3000 U+3000`（6 字节）；
/// - 行内标签：`<sup>x</sup>` 等改写成载体图片，长度随内容变化。
#[derive(Clone, Debug, Default)]
pub(crate) struct IndentMap {
    /// 按原文位置升序的编辑；源区间为空的是插入。
    edits: Vec<MapEdit>,
}

/// 一条展示层编辑：原文区间 → 展示区间。
#[derive(Clone, Debug, PartialEq, Eq)]
struct MapEdit {
    src: std::ops::Range<usize>,
    dst: std::ops::Range<usize>,
    /// 插入类编辑：恰落在插入点时与旧版一致映射到插入之后。
    insertion: bool,
}

/// 区间边界的方向：落入改写内部时，起点贴改写头、终点贴改写尾。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edge {
    Start,
    End,
}

impl IndentMap {
    /// 生成展示用 Markdown 与偏移表。
    pub(crate) fn build_display(orig: &str, indent: bool) -> (String, Self) {
        let rewrites = crate::ui::reader_inline_html::inline_html_rewrites(orig);
        let points = if indent {
            body_paragraph_starts(orig)
        } else {
            Vec::new()
        };
        if rewrites.is_empty() && points.is_empty() {
            return (orig.to_string(), Self::default());
        }
        // 事件按原文位置合并：同一位置先插缩进、再换行内标签。
        enum Ev<'a> {
            Indent(usize),
            Rewrite(&'a crate::ui::reader_inline_html::InlineHtmlRewrite),
        }
        let mut events: Vec<(usize, u8, Ev)> = Vec::with_capacity(points.len() + rewrites.len());
        for p in points {
            events.push((p, 0, Ev::Indent(p)));
        }
        for r in &rewrites {
            events.push((r.src.start, 1, Ev::Rewrite(r)));
        }
        events.sort_by_key(|(pos, order, _)| (*pos, *order));

        let mut out = String::with_capacity(orig.len() + 64);
        let mut last = 0usize;
        let mut edits = Vec::with_capacity(events.len());
        for (_, _, ev) in events {
            match ev {
                Ev::Indent(p) => {
                    if p < last || p > orig.len() {
                        continue;
                    }
                    out.push_str(&orig[last..p]);
                    let dst_start = out.len();
                    out.push_str("　　");
                    edits.push(MapEdit {
                        src: p..p,
                        dst: dst_start..out.len(),
                        insertion: true,
                    });
                    last = p;
                }
                Ev::Rewrite(r) => {
                    if r.src.start < last || r.src.end > orig.len() {
                        continue;
                    }
                    out.push_str(&orig[last..r.src.start]);
                    let dst_start = out.len();
                    out.push_str(&r.replacement);
                    edits.push(MapEdit {
                        src: r.src.clone(),
                        dst: dst_start..out.len(),
                        insertion: false,
                    });
                    last = r.src.end;
                }
            }
        }
        out.push_str(&orig[last..]);
        (out, Self { edits })
    }

    /// 是否存在首行缩进插入（复制时据此剥离行首全角空格）。
    pub(crate) fn has_indent(&self) -> bool {
        self.edits.iter().any(|e| e.insertion)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    /// 原文偏移 → 展示偏移。边界恰好落在段首时映射到缩进之后，避免高亮盖住空白。
    pub(crate) fn to_display(&self, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
        self.map_point(range.start, Edge::Start)..self.map_point(range.end, Edge::End)
    }

    fn map_point(&self, at: usize, edge: Edge) -> usize {
        let mut delta: isize = 0;
        for e in &self.edits {
            if e.insertion {
                if at >= e.src.start {
                    delta += e.dst.len() as isize;
                    continue;
                }
                break;
            }
            if at >= e.src.end {
                delta += e.dst.len() as isize - (e.src.end - e.src.start) as isize;
                continue;
            }
            if at > e.src.start {
                return match edge {
                    Edge::Start => e.dst.start,
                    Edge::End => e.dst.end,
                };
            }
            break;
        }
        (at as isize + delta).max(0) as usize
    }

    /// 展示偏移 → 原文偏移。落在缩进空格内部的边界夹回段落起点。
    pub(crate) fn to_source(&self, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
        self.unmap_point(range.start, Edge::Start)..self.unmap_point(range.end, Edge::End)
    }

    fn unmap_point(&self, at: usize, edge: Edge) -> usize {
        let mut shift: isize = 0;
        for e in &self.edits {
            if at < e.dst.start {
                break;
            }
            if at < e.dst.end {
                if e.insertion {
                    return e.src.start;
                }
                return match edge {
                    Edge::Start => e.src.start,
                    Edge::End => e.src.end,
                };
            }
            shift += e.src.len() as isize - (e.dst.end - e.dst.start) as isize;
        }
        (at as isize + shift).max(0) as usize
    }
}

/// 复制文本的回摆：首行缩进是展示层加的行首成对全角空格，复制时按行首还原。
pub(crate) fn strip_render_indent(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at_line_start = true;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if at_line_start {
            at_line_start = false;
            if ch == '　' && chars.peek() == Some(&'　') {
                chars.next();
                continue;
            }
        }
        out.push(ch);
        if ch == '\n' {
            at_line_start = true;
        }
    }
    out
}

/// 顶层正文段落（排除标题、列表、代码块与纯图片段落）的起始偏移。
pub(super) fn body_paragraph_starts(markdown: &str) -> Vec<usize> {
    use gpui_kit::component::text::markdown_ast::Node;
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(markdown, &options)
    }))
    .ok()
    .and_then(|result| result.ok());
    let Some(Node::Root(root)) = parsed else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for node in &root.children {
        let Node::Paragraph(paragraph) = node else {
            continue;
        };
        if image_paragraph_image(paragraph).is_some() {
            continue;
        }
        if let Some(pos) = node.position() {
            out.push(pos.start.offset);
        }
    }
    out
}

// ---------- 图片默认居中（渲染层） ----------

/// 居中图片块的扩展名。
pub(crate) const CENTER_IMAGE_NAME: &str = "fullfold-center-image";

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
}

/// 段落是否「只有一个图片」：允许空白文本节点，允许外面套一层链接。
/// 返回图片节点与链接地址；混合图文段落返回 `None`，保持 TextView 原生内联排版。
pub(super) fn image_paragraph_image<'a>(
    paragraph: &'a gpui_kit::component::text::markdown_ast::Paragraph,
) -> Option<(&'a gpui_kit::component::text::markdown_ast::Image, Option<String>)> {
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

pub(super) fn centered_image_data(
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
    let (width, height) = match sizes.get(&dest) {
        Some(&(w, h)) => (Some(w), Some(h)),
        None => (None, None),
    };
    // 图注：title 优先，缺省回退到 alt（主流阅读器都展示 alt）。
    let title = image
        .title
        .clone()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .or_else(|| {
            let alt = image.alt.trim();
            (!alt.is_empty()).then(|| alt.to_string())
        });
    Some(CenteredImage {
        dest,
        alt: image.alt.clone(),
        title,
        width,
        height,
        link,
    })
}

/// 可交互图片的稳定元素 id：click 记账只在带全局 id 的交互元素上注册，
/// 无 id 的 img 收得到 mouse_down 但永远收不到 click。源文档字节偏移跨重建稳定。
pub(super) fn interactive_image_id(prefix: &str, node: &MarkdownNode) -> ElementId {
    let start = node.source_range().map(|range| range.start).unwrap_or(0);
    ElementId::Name(format!("{prefix}:{start}").into())
}

/// 纯图片段落改画成整行居中块（含图注）；链接包裹的图片保留原跳转行为，
/// 未包链接的本地静态图点击打开单图灯箱（动图不接管）。
pub(crate) struct CenteredImagePlugin {
    sizes: HashMap<String, (f32, f32)>,
    resolver: crate::reader_images::ReaderImageResolver,
    base_url: Option<String>,
    on_click: Option<crate::reader_images::ImageClickFn>,
}

impl CenteredImagePlugin {
    pub(crate) fn new(
        sizes: HashMap<String, (f32, f32)>,
        resolver: crate::reader_images::ReaderImageResolver,
        base_url: Option<String>,
        on_click: Option<crate::reader_images::ImageClickFn>,
    ) -> Self {
        Self {
            sizes,
            resolver,
            base_url,
            on_click,
        }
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

    fn render(&self, node: &MarkdownNode, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let Some(data) = node.data::<CenteredImage>() else {
            return div().into_any_element();
        };
        let build_image = || {
            let mut image = img(self.resolver.source(&data.dest)).object_fit(ObjectFit::Contain);
            match (data.width, data.height) {
                (Some(width), Some(height)) => image.w(px(width)).h(px(height)),
                // 旧条目没有版位记录：与原生图片同样的策略，解码后按固有尺寸限制在列宽内。
                _ => image.max_w(relative(1.)),
            }
        };
        let image: AnyElement = if let Some(link) = data.link.as_deref() {
            if let Some(target) = resolve_link_url(link, self.base_url.as_deref()) {
                // 与灯箱分支同样拦下拖选冒泡，图链点击才收得到。
                build_image()
                    .id(interactive_image_id("reader-img", node))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| cx.open_url(&target))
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
                .on_click(move |_, window, cx| {
                    handler(&dest, window, cx);
                })
                .into_any_element()
        } else {
            build_image().into_any_element()
        };
        let mut block = v_flex()
            .w_full()
            .items_center()
            .justify_center()
            .py(px(4.))
            .child(image);
        if let Some(title) = &data.title {
            let mut caption_color = window.text_style().color;
            caption_color.a *= 0.62;
            block = block.child(
                div()
                    .mt(px(6.))
                    .max_w(relative(1.))
                    .text_size(px(12.))
                    .line_height(relative(1.4))
                    .text_color(caption_color)
                    .child(title.clone()),
            );
        }
        block.into_any_element()
    }
}
