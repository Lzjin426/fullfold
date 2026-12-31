//! Reader text, image, and highlight helpers.

use super::*;
use super::image_resize::image_paragraph_image;

pub(super) fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 阅读顶栏纯图标按钮的悬停提示 key（含专注阅读与所有工具按钮）。
pub(crate) fn is_reader_top_tip_key(key: &str) -> bool {
    matches!(
        key,
        "rp:focus"
            | "rp:find"
            | "rp:typo"
            | "rp:translate"
            | "rp:annotations"
            | "rp:archive"
            | "rp:more"
            | "rp:inspector"
            | "popout:pin"
            | "popout:close"
    )
}

/// 阅读顶栏右侧实际渲染的图标按钮（从左到右）；tooltip 槽位据此动态倒序计算。
/// 「纯净阅读 / 网页快照」是带文字的分段控件，不参与图标槽位；
/// 「在浏览器打开原网页」已收进「更多」。页内查找只在纯净阅读时渲染。
/// 划词标注入口在文章快照态或存在标注时渲染（图标 + 数量徽章）。
pub(crate) fn visible_reader_tools(
    is_article: bool,
    find_visible: bool,
    annotations_visible: bool,
) -> Vec<&'static str> {
    let mut tools = Vec::with_capacity(8);
    if is_article {
        if find_visible {
            tools.push("rp:find");
        }
        tools.push("rp:typo");
        tools.push("rp:translate");
        if annotations_visible {
            tools.push("rp:annotations");
        }
    }
    tools.push("rp:archive");
    tools.push("rp:more");
    tools.push("rp:inspector");
    tools
}

/// 阅读区静态缩略图回退选图：按真实文件头嗅探动静——静态图（含 `.webp`/`.avif`）优先原图，
/// 真动图与无法判定动静的容器回退静态首帧缩略图；动图原件播放由调用方另取
/// `original_for_preview` 交有界播放器。
pub(crate) fn preferred_reader_image(
    original: Option<PathBuf>,
    thumb_1024: Option<PathBuf>,
    thumb_512: Option<PathBuf>,
) -> Option<PathBuf> {
    let original = original.filter(|path| crate::animated_images::is_safe_static_original(path));
    original.or(thumb_1024).or(thumb_512)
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

/// 去掉轻量行内 Markdown 标记后比较，避免含加粗/行内代码的选区掉进
/// `markdown.find(quote)` 被前面同词句劫持。
fn plain_inline_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(ch, '*' | '_' | '`' | '~') {
            continue;
        }
        out.push(ch);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 把字节区间夹到 UTF-8 字符边界（异常选区/映射偏移也不能让后续切片 panic）。
pub(super) fn clamp_byte_range(text: &str, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let len = text.len();
    let start = text.floor_char_boundary(range.start.min(len));
    let end = text.ceil_char_boundary(range.end.min(len)).max(start);
    start..end
}

pub(super) fn resolve_highlight_source_range(markdown: &str, hl: &Highlight) -> Option<std::ops::Range<usize>> {
    let offsets_valid = |start: usize, end: usize| {
        start < end
            && end <= markdown.len()
            && markdown.is_char_boundary(start)
            && markdown.is_char_boundary(end)
    };
    if offsets_valid(hl.start, hl.end) {
        let slice = &markdown[hl.start..hl.end];
        if hl.quote.is_empty()
            || slice == hl.quote
            || slice.contains(&hl.quote)
            || plain_inline_text(slice) == plain_inline_text(&hl.quote)
        {
            return Some(hl.start..hl.end);
        }
    }
    if !hl.quote.is_empty() {
        // 正文被 Quiet 同步改写导致偏移漂移：引文 + 前后语境 + 相对位置消歧。
        if let Some(range) = fullfold_core::highlight::locate_quote(
            markdown,
            &hl.quote,
            &hl.prefix,
            &hl.suffix,
            hl.start,
        ) {
            return Some(range);
        }
        // 旧数据没有语境字段：退化为首次出现（兼容旧库）。
        if hl.prefix.is_empty() && hl.suffix.is_empty() {
            if let Some(pos) = markdown.find(&hl.quote) {
                return Some(pos..pos + hl.quote.len());
            }
        }
    }
    if offsets_valid(hl.start, hl.end) {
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

// IndentMap 拆分到 indent_map.rs，保持 logic.rs 在单文件体量红线内。
pub(crate) use super::indent_map::IndentMap;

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

// ---------- X 短推文头部重复标题去重 ----------

pub(super) fn normalize_title_match_chars(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
        }
    }
    out
}

pub(super) fn strip_trailing_ellipsis(text: &str) -> (&str, bool) {
    let mut s = text.trim();
    let mut had = false;
    loop {
        if let Some(rest) = s.strip_suffix('…') {
            s = rest.trim_end();
            had = true;
        } else if let Some(rest) = s.strip_suffix("...") {
            s = rest.trim_end();
            had = true;
        } else if let Some(rest) = s.strip_suffix('⋯') {
            s = rest.trim_end();
            had = true;
        } else {
            break;
        }
    }
    (s, had)
}

pub(super) fn is_x_tweet_source(item: &Item) -> bool {
    let is_x_site = fullfold_core::sites::display_site_name(item.source_url.as_deref())
        .as_deref()
        == Some("X");
    let is_x_platform = item
        .platform
        .as_deref()
        .is_some_and(|p| p.eq_ignore_ascii_case("x") || p.eq_ignore_ascii_case("twitter"));
    if !is_x_site && !is_x_platform {
        return false;
    }
    if let Some(url) = item.source_url.as_deref() {
        let lower = url.to_ascii_lowercase();
        if lower.contains("/article/") || lower.contains("/articles/") {
            return false;
        }
    }
    true
}

/// 提取正文首个文本段落的纯文本（跳过前置图片/视频块；若正文以 Markdown 标题开头说明是独立文章，返回 `None`）。
pub(super) fn first_body_paragraph_text(markdown: &str) -> Option<String> {
    use gpui_kit::component::text::markdown_ast::Node;
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(markdown, &options)
    }))
    .ok()
    .and_then(|res| res.ok())?;
    let Node::Root(root) = parsed else {
        return None;
    };
    for node in &root.children {
        match node {
            Node::Heading(_) => return None,
            Node::Html(_) | Node::ThematicBreak(_) => continue,
            Node::Paragraph(para) => {
                if image_paragraph_image(para).is_some()
                    || crate::ui::reader_video::parse_video_block_node(node).is_some()
                {
                    continue;
                }
                let text = heading_text(&para.children);
                if !text.trim().is_empty() {
                    return Some(text);
                }
            }
            _ => continue,
        }
    }
    None
}

/// 判断阅读器顶部是否应隐藏与正文首段重复的 X 短推文大标题。
///
/// 仅当来源属于 X/Twitter（非 X Articles 独立文章），且去掉省略号规整后的 `item.title`
/// 与正文首段纯文本前缀高度重合时返回 `true`；其余文章与 X Articles 独立标题一律保留大标题。
pub(crate) fn should_hide_duplicate_title(item: &Item, markdown: &str) -> bool {
    if !is_x_tweet_source(item) || x_post::is_article(markdown) {
        return false;
    }
    let (core_title, had_ellipsis) = strip_trailing_ellipsis(&item.title);
    let title_norm = normalize_title_match_chars(core_title);
    let title_chars = title_norm.chars().count();
    if title_chars == 0 {
        return false;
    }
    let Some(first_para) = first_body_paragraph_text(x_post::body(item, markdown)) else {
        return false;
    };
    let para_norm = normalize_title_match_chars(&first_para);
    if !para_norm.starts_with(&title_norm) {
        return false;
    }
    let para_chars = para_norm.chars().count();
    if para_norm == title_norm {
        return true;
    }
    if had_ellipsis {
        return title_chars >= 4;
    }
    // 无省略号但正文首段以完整 title 开头：要求 title 长度足够代表首句或占首段主体，
    // 防止极短独立标题恰好与首段前两字相同被误杀。
    title_chars >= 12 || title_chars * 10 >= para_chars * 6
}

/// 阅读器当前预设命中的实际字族（未命中返回 `None`，走平台回退字体栈）。
pub(crate) fn current_reader_font_family(preset: &str, cx: &App) -> Option<String> {
    resolve_reader_font(preset, available_fonts(cx)).map(|family| family.to_string())
}
