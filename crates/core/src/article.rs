//! 文章正文：纯文本、HTML 清洗、URL 重写与 Quiet DocxXML 导出。

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use ammonia::Builder;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use url::Url;

use crate::api::InsertPosition;
use crate::quiet_md;

/// 正文进索引的最大字节数。
pub(crate) const ARTICLE_TEXT_LIMIT: usize = 200 * 1024;

/// 规范化 URL：去 fragment、去末尾斜杠、host/scheme 小写。
pub(crate) fn normalize_url(value: Option<&str>) -> String {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return String::new();
    };
    match Url::parse(value) {
        Ok(mut url) => {
            url.set_fragment(None);
            let mut text = url.to_string();
            while text.ends_with('/') {
                text.pop();
            }
            text
        }
        Err(_) => value.to_string(),
    }
}

/// 相对 URL 按来源页解析；失败时原样返回。
pub(crate) fn resolve_url(base: &str, value: &str) -> String {
    if let Ok(url) = Url::parse(value) {
        return url.to_string();
    }
    if let Ok(base) = Url::parse(base) {
        if let Ok(url) = base.join(value) {
            return url.to_string();
        }
    }
    value.to_string()
}

/// Markdown 转纯文本；标题/段落/列表项之间保留换行。
pub(crate) fn plain_text(markdown: &str) -> String {
    let mut out = String::new();
    let mut in_image = false;
    for event in Parser::new_ext(markdown, Options::all()) {
        match event {
            Event::Start(Tag::Image { .. }) => in_image = true,
            Event::End(TagEnd::Image) => in_image = false,
            Event::Text(text) | Event::Code(text) if !in_image => out.push_str(&text),
            Event::InlineMath(text) | Event::DisplayMath(text) => out.push_str(&text),
            Event::SoftBreak if !in_image => out.push(' '),
            Event::HardBreak => out.push('\n'),
            Event::End(TagEnd::Paragraph)
            | Event::End(TagEnd::Heading(_))
            | Event::End(TagEnd::Item)
            | Event::End(TagEnd::CodeBlock) => out.push('\n'),
            _ => {}
        }
    }
    out.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 截断到索引上限，且不切断 UTF-8 字符。
pub(crate) fn truncate_utf8(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_string()
}

/// 正文进索引的文本，最多 200KB。
pub(crate) fn index_text(markdown: &str) -> String {
    truncate_utf8(&plain_text(markdown), ARTICLE_TEXT_LIMIT)
}

/// 第一个非空标题。
pub(crate) fn first_heading(markdown: &str) -> Option<String> {
    let mut in_heading = false;
    let mut text = String::new();
    for event in Parser::new_ext(markdown, Options::all()) {
        match event {
            Event::Start(Tag::Heading { .. }) => {
                in_heading = true;
                text.clear();
            }
            Event::Text(value) if in_heading => text.push_str(&value),
            Event::End(TagEnd::Heading(_)) if in_heading => {
                let title = text.trim();
                if !title.is_empty() {
                    return Some(title.to_string());
                }
                in_heading = false;
            }
            _ => {}
        }
    }
    None
}

/// 把 Markdown 里**图片**的远程地址替换成本地相对路径。
///
/// 只改 `![alt](dest)` 的目标，不碰普通超链接、HTML 属性与代码块里的示例，
/// 避免把正文里的 `https://…` 文字或代码示例一起改掉。
pub(crate) fn rewrite_markdown_urls(markdown: &str, mapping: &HashMap<String, String>) -> String {
    if mapping.is_empty() {
        return markdown.to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for raw_line in markdown.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some((fch, flen)) = fence {
            lines.push(line.to_string());
            if is_closing_fence(line, fch, flen) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(line) {
            fence = Some(opened);
            lines.push(line.to_string());
            continue;
        }
        lines.push(rewrite_image_dests(line, &mapping));
    }
    let mut out = lines.join("\n");
    if markdown.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn rewrite_image_dests(line: &str, mapping: &HashMap<String, String>) -> String {
    let code = quiet_md::code_ranges(line);
    let mut out = String::with_capacity(line.len());
    let mut i = 0usize;
    while i < line.len() {
        if let Some(range) = code.iter().find(|range| range.contains(&i)) {
            out.push_str(&line[i..range.end]);
            i = range.end;
            continue;
        }
        // `\![…]` 是转义后的字面量，不是图片。
        let escaped = i > 0 && line.as_bytes()[i - 1] == b'\\';
        if !escaped && line[i..].starts_with("![") {
            if let Some((alt, dest, end)) = parse_markdown_image(line, i) {
                if let Some(local) = lookup_local(&dest, mapping) {
                    out.push_str(&format!("![{alt}]({local})"));
                    i = end;
                    continue;
                }
            }
        }
        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        out.push_str(&line[i..i + ch_len]);
        i += ch_len;
    }
    out
}

fn lookup_local(dest: &str, mapping: &HashMap<String, String>) -> Option<String> {
    let direct = mapping.get(dest);
    if let Some(local) = direct {
        return Some(local.clone());
    }
    let normalized = dest.replace('\\', "/");
    mapping
        .get(&normalized)
        .or_else(|| {
            dest.strip_prefix("files/")
                .and_then(|rel| mapping.get(rel))
        })
        .cloned()
}

/// 快照文件位于条目的 `files/` 目录内，`img src` 必须相对它解析，
/// 因此去掉本地相对路径的 `files/` 前缀，避免浏览器解析成 `files/files/...`。
pub(crate) fn snapshot_relative(local: &str) -> &str {
    local.strip_prefix("files/").unwrap_or(local)
}

/// 用 ammonia 清洗整页 HTML，并把已下载图片的 src 重写成本地相对路径。
pub(crate) fn sanitize_html(
    source_html: &str,
    source_url: &str,
    mapping: &HashMap<String, String>,
) -> String {
    let map = mapping.clone();
    let base = source_url.to_string();
    let mut builder = Builder::default();
    builder
        .add_generic_attributes(["style", "class"])
        .attribute_filter(move |element, attribute, value| {
            if element == "img" {
                if attribute == "src" {
                    let resolved = resolve_url(&base, value);
                    let normalized = normalize_url(Some(value));
                    let local = map
                        .get(value)
                        .or_else(|| map.get(&resolved))
                        .or_else(|| map.get(&normalized));
                    if let Some(local) = local {
                        return Some(Cow::Owned(snapshot_relative(local).to_string()));
                    }
                } else if attribute == "srcset" || attribute == "sizes" {
                    return None;
                }
            }
            Some(Cow::Borrowed(value))
        });
    builder.clean(source_html).to_string()
}

/// Markdown 转 HTML，用于扩展没给 HTML 时的兜底。
pub(crate) fn markdown_to_html(markdown: &str) -> String {
    let mut out = String::new();
    html::push_html(&mut out, Parser::new_ext(markdown, Options::all()));
    out
}

/// 生成 Quiet DocxXML 片段与需要复制的资源文件。
///
/// 产出遵循 Quiet 自己的 `docxml.rs` 读写规则：公式用 `<latex>`、代码块带
/// `<pre lang="…">`、任务列表用 `<checkbox done="…">`、来源用可点击 `<a href>`，
/// 图片一律作块级元素（不嵌在 `<p>` 里），并附带高亮批注。
#[allow(clippy::too_many_arguments)]
pub(crate) fn quiet_export(
    item_dir: &Path,
    title: &str,
    markdown: &str,
    source_url: Option<&str>,
    cover: Option<&str>,
    highlights: &[crate::api::Highlight],
    excerpt: Option<&str>,
) -> (String, Vec<PathBuf>) {
    let mut assets: Vec<PathBuf> = Vec::new();
    let mut asset_map: HashMap<String, String> = HashMap::new();

    if let Some(cover) = cover {
        let path = item_dir.join(cover);
        if path.is_file() {
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                asset_map.insert(cover.replace('\\', "/"), name.to_string());
                assets.push(path);
            }
        }
    }
    let inline_dir = item_dir.join("files").join("inline");
    if let Ok(entries) = fs::read_dir(&inline_dir) {
        let mut files: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        files.sort();
        for path in files {
            if !path.is_file() {
                continue;
            }
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                let relative = format!("files/inline/{name}");
                asset_map.insert(relative, name.to_string());
                assets.push(path);
            }
        }
    }

    let referenced: HashSet<String> = image_destinations(markdown).into_iter().collect();
    let mut out = String::new();
    out.push_str("<title>");
    out.push_str(&escape_xml(title));
    out.push_str("</title>");

    if let Some(cover) = cover {
        if !referenced.contains(cover) {
            if let Some(name) = asset_map.get(&cover.replace('\\', "/")) {
                out.push_str(&format!("<img src=\".assets/{}\"/>", escape_xml(name)));
            }
        }
    }

    let mut in_image = false;
    let mut in_table_head = false;
    let mut table_body_open = false;
    // 段落延迟打开：只含图片的段落要退化成块级图片。
    let mut p_pending = false;
    let mut p_open = false;
    // 只有真正的段落才允许补 `<p>`：标题/列表项/表格单元格里不能出现 `<p>`。
    let mut in_paragraph = false;
    let mut task_stack: Vec<bool> = Vec::new();
    let mut task_open = 0usize;
    // 链接与行内样式都延迟打开，并严格后开先闭：块级图片不能被 `<a>`/`<strong>` 包住。
    let mut inline: Vec<InlineEl> = Vec::new();
    // 任何行内事件到来前先补齐 `<p>` 开头并打开待定的行内标签。
    let ensure_p = |out: &mut String, pending: &mut bool, open: &mut bool| {
        if *pending && !*open {
            out.push_str("<p>");
            *open = true;
            *pending = false;
        }
    };
    let open_inline = |out: &mut String, inline: &mut Vec<InlineEl>| {
        for el in inline.iter_mut() {
            if !matches!(el.state, InlineState::Open) {
                out.push_str(&el.open_tag());
                el.state = InlineState::Open;
            }
        }
    };
    // 图片前把已打开的行内标签逆序关掉，并记住它们以便图片后重开。
    // 逆序关掉已打开的行内标签并记住它们：图片/块级公式后若有文字再按原序重开。
    let suspend_inline = |out: &mut String, inline: &mut Vec<InlineEl>| {
        for el in inline.iter_mut().rev() {
            if matches!(el.state, InlineState::Open) {
                out.push_str(el.close_tag());
                el.state = InlineState::Suspended;
            }
        }
    };
    for event in Parser::new_ext(markdown, Options::all()) {
        match event {
            Event::Start(Tag::Paragraph) => {
                p_pending = true;
                in_paragraph = true;
            }
            Event::End(TagEnd::Paragraph) => {
                suspend_inline(&mut out, &mut inline);
                in_paragraph = false;
                if p_open {
                    out.push_str("</p>");
                }
                p_pending = false;
                p_open = false;
                inline.clear();
            }
            Event::Start(Tag::Heading { level, .. }) => {
                out.push_str(&format!("<{level}>"));
                p_pending = false;
            }
            Event::End(TagEnd::Heading(level)) => {
                suspend_inline(&mut out, &mut inline);
                out.push_str(&format!("</{level}>"));
                inline.clear();
            }
            Event::Start(Tag::BlockQuote(_)) => out.push_str("<blockquote>"),
            Event::End(TagEnd::BlockQuote(_)) => out.push_str("</blockquote>"),
            Event::Start(Tag::List(ordered)) => {
                if ordered.is_some() {
                    out.push_str("<ol>");
                } else {
                    out.push_str("<ul>");
                }
            }
            Event::End(TagEnd::List(ordered)) => {
                if ordered {
                    out.push_str("</ol>");
                } else {
                    out.push_str("</ul>");
                }
            }
            Event::Start(Tag::Item) => {
                out.push_str("<li>");
                task_stack.push(false);
            }
            Event::End(TagEnd::Item) => {
                suspend_inline(&mut out, &mut inline);
                inline.clear();
                if task_stack.pop().unwrap_or(false) {
                    out.push_str("</checkbox>");
                    task_open = task_open.saturating_sub(1);
                }
                out.push_str("</li>");
            }
            Event::TaskListMarker(done) => {
                out.push_str(if done {
                    "<checkbox done=\"true\">"
                } else {
                    "<checkbox done=\"false\">"
                });
                if let Some(last) = task_stack.last_mut() {
                    *last = true;
                }
                task_open += 1;
            }
            Event::Start(Tag::Table(_)) => {
                table_body_open = false;
                out.push_str("<table>");
            }
            Event::End(TagEnd::Table) => {
                if table_body_open {
                    out.push_str("</tbody>");
                    table_body_open = false;
                }
                out.push_str("</table>");
            }
            Event::Start(Tag::TableHead) => {
                in_table_head = true;
                out.push_str("<thead><tr>");
            }
            Event::End(TagEnd::TableHead) => {
                in_table_head = false;
                table_body_open = true;
                out.push_str("</tr></thead><tbody>");
            }
            Event::Start(Tag::TableRow) => out.push_str("<tr>"),
            Event::End(TagEnd::TableRow) => out.push_str("</tr>"),
            Event::Start(Tag::TableCell) => {
                out.push_str(if in_table_head { "<th>" } else { "<td>" });
            }
            Event::End(TagEnd::TableCell) => {
                suspend_inline(&mut out, &mut inline);
                inline.clear();
                out.push_str(if in_table_head { "</th>" } else { "</td>" });
            }
            Event::Start(Tag::Strong) => inline.push(InlineEl::style(InlineStyle::Strong)),
            Event::End(TagEnd::Strong) => close_inline(&mut out, &mut inline),
            Event::Start(Tag::Emphasis) => inline.push(InlineEl::style(InlineStyle::Emphasis)),
            Event::End(TagEnd::Emphasis) => close_inline(&mut out, &mut inline),
            Event::Start(Tag::Strikethrough) => {
                inline.push(InlineEl::style(InlineStyle::Strikethrough))
            }
            Event::End(TagEnd::Strikethrough) => close_inline(&mut out, &mut inline),
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    pulldown_cmark::CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '+' && c != '#')
                        .to_string(),
                    pulldown_cmark::CodeBlockKind::Indented => String::new(),
                };
                if lang.is_empty() {
                    out.push_str("<pre><code>");
                } else {
                    out.push_str(&format!("<pre lang=\"{}\"><code>", escape_xml(&lang)));
                }
            }
            Event::End(TagEnd::CodeBlock) => out.push_str("</code></pre>"),
            Event::Start(Tag::Link { dest_url, .. }) => {
                // 等真正有行内文字时再吐 `<a>`，避免把块级图片包进链接。
                inline.push(InlineEl::link(dest_url.to_string()));
            }
            Event::End(TagEnd::Link) => close_inline(&mut out, &mut inline),
            Event::Start(Tag::Image { dest_url, .. }) => {
                in_image = true;
                let src = image_src(&dest_url, &asset_map);
                let img = format!("<img src=\"{}\"/>", escape_xml(&src));
                // 图片一律作块级元素：先逆序关掉已打开的行内标签，再关段落，
                // 绝不产生 `<p><a><strong>…</p><img/></a></strong>` 这种交叉标签。
                suspend_inline(&mut out, &mut inline);
                if p_open {
                    out.push_str("</p>");
                    p_open = false;
                }
                out.push_str(&img);
                // 同一段落里图片后面还有文字时，下一个行内事件会重开 `<p>` 与这些标签。
                // 标题/列表项/表格单元格里没有 `<p>` 可开，不能补。
                p_pending = in_paragraph;
            }
            Event::End(TagEnd::Image) => in_image = false,
            Event::Text(text) if !in_image => {
                ensure_p(&mut out, &mut p_pending, &mut p_open);
                open_inline(&mut out, &mut inline);
                out.push_str(&escape_xml(&text));
            }
            Event::Code(code) if !in_image => {
                ensure_p(&mut out, &mut p_pending, &mut p_open);
                open_inline(&mut out, &mut inline);
                out.push_str("<code>");
                out.push_str(&escape_xml(&code));
                out.push_str("</code>");
            }
            Event::InlineMath(math) if !in_image => {
                ensure_p(&mut out, &mut p_pending, &mut p_open);
                open_inline(&mut out, &mut inline);
                out.push_str(&format!(
                    "<latex>{}</latex>",
                    escape_xml(&math.replace("\r\n", "\n"))
                ));
            }
            Event::DisplayMath(math) if !in_image => {
                suspend_inline(&mut out, &mut inline);
                if p_open {
                    out.push_str("</p>");
                    p_open = false;
                }
                p_pending = in_paragraph;
                out.push_str(&format!(
                    "<p align=\"center\"><latex>{}</latex></p>",
                    escape_xml(&math.replace("\r\n", "\n"))
                ));
            }
            Event::SoftBreak if !in_image => out.push(' '),
            Event::HardBreak if !in_image => {
                ensure_p(&mut out, &mut p_pending, &mut p_open);
                open_inline(&mut out, &mut inline);
                out.push_str("<br/>");
            }
            Event::Rule => {
                if p_open {
                    out.push_str("</p>");
                    p_open = false;
                }
                p_pending = false;
                out.push_str("<hr/>");
            }
            Event::Html(_) | Event::InlineHtml(_) => {}
            _ => {}
        }
    }
    let _ = task_open;

    if highlights_selected(highlights) {
        out.push_str("<h2>划词高亮与批注</h2>");
        let mut ordered: Vec<&crate::api::Highlight> = highlights.iter().collect();
        ordered.sort_by_key(|h| (h.start, h.end));
        for hl in ordered {
            let quote = hl.quote.replace("\r\n", "\n").replace('\r', "\n");
            let quote = quote.trim();
            let note = hl.note.replace("\r\n", "\n").replace('\r', "\n");
            let note = note.trim();
            if quote.is_empty() && note.is_empty() {
                continue;
            }
            out.push_str("<blockquote>");
            if !quote.is_empty() {
                out.push_str("<p>");
                out.push_str(&escape_xml(&quote.replace('\n', " ")));
                out.push_str("</p>");
            }
            if !note.is_empty() {
                out.push_str("<p>");
                out.push_str(&escape_xml("批注："));
                for (idx, line) in note.split('\n').enumerate() {
                    if idx > 0 {
                        out.push_str("<br/>");
                    }
                    out.push_str(&escape_xml(line));
                }
                out.push_str("</p>");
            }
            out.push_str("</blockquote>");
        }
    }

    if let Some(ex) = excerpt.map(str::trim).filter(|s| !s.is_empty()) {
        if markdown.trim().is_empty() {
            out.push_str("<p>");
            out.push_str(&escape_xml(&format!("摘要：{}", one_line(ex))));
            out.push_str("</p>");
        }
    }

    if let Some(url) = source_url.map(str::trim).filter(|url| !url.is_empty()) {
        out.push_str("<p><a href=\"");
        out.push_str(&escape_xml(url));
        out.push_str("\">");
        out.push_str(&escape_xml(url));
        out.push_str("</a></p>");
    }

    (out, assets)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InlineState {
    /// 还没吐开标签：等有行内内容时再开。
    Pending,
    /// 已吐开标签，需要对应闭标签。
    Open,
    /// 被块级图片临时关掉，图片后若有文字要原序重开。
    Suspended,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InlineStyle {
    Strong,
    Emphasis,
    Strikethrough,
}

struct InlineEl {
    style: Option<InlineStyle>,
    href: Option<String>,
    state: InlineState,
}

impl InlineEl {
    fn style(style: InlineStyle) -> Self {
        Self {
            style: Some(style),
            href: None,
            state: InlineState::Pending,
        }
    }
    fn link(href: String) -> Self {
        Self {
            style: None,
            href: Some(href),
            state: InlineState::Pending,
        }
    }
    fn open_tag(&self) -> String {
        match (&self.style, &self.href) {
            (Some(InlineStyle::Strong), _) => "<strong>".to_string(),
            (Some(InlineStyle::Emphasis), _) => "<em>".to_string(),
            (Some(InlineStyle::Strikethrough), _) => "<s>".to_string(),
            (None, Some(href)) => format!("<a href=\"{}\">", escape_xml(href)),
            _ => String::new(),
        }
    }
    fn close_tag(&self) -> &'static str {
        match (&self.style, &self.href) {
            (Some(InlineStyle::Strong), _) => "</strong>",
            (Some(InlineStyle::Emphasis), _) => "</em>",
            (Some(InlineStyle::Strikethrough), _) => "</s>",
            (None, Some(_)) => "</a>",
            _ => "",
        }
    }
}

/// 关掉栈顶的行内标签；从未打开过的（纯图片包裹）什么都不吐。
fn close_inline(out: &mut String, inline: &mut Vec<InlineEl>) {
    match inline.pop() {
        Some(el) if matches!(el.state, InlineState::Open) => out.push_str(el.close_tag()),
        // Suspended：图片后面没有文字，标签已经关过，不再重开也不再补闭标签。
        _ => {}
    }
}

fn highlights_selected(highlights: &[crate::api::Highlight]) -> bool {
    !highlights.is_empty()
}

/// 生成面向 `quiet import` 的 Markdown 文本与同级图片资源列表。
///
/// 输出前会把正文交给 `quiet_md` 做面向 Quiet 的清洗：中和 `[[…]]`、修块级公式、
/// 保护表格与代码块、展开 HTML 残留，并按需补标签/日期/来源。
#[allow(clippy::too_many_arguments)]
pub(crate) fn quiet_markdown_article(
    item_dir: &Path,
    title: &str,
    markdown: &str,
    source_url: Option<&str>,
    author: Option<&str>,
    published_at: Option<&str>,
    tags: &[String],
    added_at: Option<&str>,
    excerpt: Option<&str>,
    cover: Option<&str>,
    note: &str,
    highlights: &[crate::api::Highlight],
    include_highlights: bool,
) -> (String, Vec<PathBuf>) {
    let mut assets: Vec<PathBuf> = Vec::new();
    let mut mapping: HashMap<String, String> = HashMap::new();

    if let Some(cover) = cover {
        let path = item_dir.join(cover);
        if path.is_file() {
            let abs = path.to_string_lossy().replace('\\', "/");
            mapping.insert(cover.replace('\\', "/"), abs);
            assets.push(path);
        }
    }
    let inline_dir = item_dir.join("files").join("inline");
    if let Ok(entries) = fs::read_dir(&inline_dir) {
        let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        files.sort();
        for path in files {
            if !path.is_file() {
                continue;
            }
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                let rel = format!("files/inline/{name}");
                let abs = path.to_string_lossy().replace('\\', "/");
                mapping.insert(rel, abs);
                assets.push(path);
            }
        }
    }

    let referenced: HashSet<String> = image_destinations(markdown).into_iter().collect();
    let mut out = String::new();

    // 元信息引用块（作者 / 日期 / 剪藏日期 / 标签 / 来源链接）
    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(author) = author.map(str::trim).filter(|s| !s.is_empty()) {
        meta_parts.push(format!("作者：{}", one_line(author)));
    }
    if let Some(date) = published_at.map(str::trim).filter(|s| !s.is_empty()) {
        meta_parts.push(format!("日期：{}", one_line(date)));
    }
    if let Some(date) = capture_date(added_at) {
        meta_parts.push(format!("剪藏：{date}"));
    }
    if !tags.is_empty() {
        meta_parts.push(format!("标签：{}", tags.join("、")));
    }
    if let Some(url) = source_url.map(str::trim).filter(|s| !s.is_empty()) {
        let dest = quiet_md::escape_link_dest(url);
        meta_parts.push(format!("原文：[{url}]({dest})"));
    }
    if !meta_parts.is_empty() {
        out.push_str("> ");
        out.push_str(&quiet_md::defuse_callout(&meta_parts.join(" · ")));
        out.push_str("\n\n");
    }

    // 标题层级：上方已有 h2 小节时，正文里的 h1 会倒挂，统一降级。
    let mut heading_sections = false;

    if !note.trim().is_empty() {
        heading_sections = true;
        out.push_str("## 备注\n\n");
        out.push_str(&quiet_md::sanitize_quiet_block_text(note));
        out.push_str("\n\n");
    }

    if include_highlights && !highlights.is_empty() {
        heading_sections = true;
        out.push_str("## 划词高亮与批注\n\n");
        let mut ordered: Vec<&crate::api::Highlight> = highlights.iter().collect();
        ordered.sort_by_key(|h| (h.start, h.end));
        for hl in ordered {
            let quote = quiet_md::sanitize_quiet_annotation(&hl.quote);
            if !quote.is_empty() {
                for (idx, line) in quote.split('\n').enumerate() {
                    if line.trim().is_empty() {
                        out.push_str(">\n");
                    } else if idx == 0 {
                        out.push_str(&format!("> {}\n", quiet_md::defuse_callout(line)));
                    } else {
                        out.push_str(&format!("> {}\n", quiet_md::escape_block_start(line)));
                    }
                }
                out.push('\n');
            }
            let note = quiet_md::sanitize_quiet_annotation(&hl.note);
            if !note.is_empty() {
                for (idx, line) in note.split('\n').enumerate() {
                    if idx == 0 {
                        out.push_str(&format!("批注：{line}\n"));
                    } else {
                        out.push_str(&format!("{line}\n"));
                    }
                }
                out.push('\n');
            }
        }
        out.push_str("---\n\n");
    }

    let cleaned = {
        let rewritten = rewrite_markdown_urls(markdown, &mapping);
        let normalized = normalize_markdown_images_for_quiet(&rewritten);
        quiet_md::prepare_quiet_markdown(&normalized)
    };
    let body_empty = cleaned.trim().is_empty();

    let cover_block = match cover {
        Some(cover) if !referenced.contains(cover) => mapping
            .get(&cover.replace('\\', "/"))
            .map(|local| format!("![{}]({})\n\n", sanitize_image_alt(title), local)),
        _ => None,
    };
    if let Some(block) = &cover_block {
        out.push_str(block);
    }

    let demote = heading_sections
        && first_heading_level(&cleaned).is_some_and(|level| level == 1);
    let body = quiet_md::fix_heading_levels(&cleaned, title, demote);
    let body = body.trim();
    if !body.is_empty() {
        out.push_str(body);
        out.push('\n');
    } else if body_empty {
        // 纯图/提取失败的网页：不写空白文档，给摘要、来源与封面兜底。
        out.push_str("（网页正文未提取到文字内容，已保留封面与来源）\n\n");
        if let Some(ex) = excerpt.map(str::trim).filter(|s| !s.is_empty()) {
            let ex = quiet_md::sanitize_quiet_annotation(&one_line(ex));
            out.push_str(&format!("> 摘要：{ex}\n\n"));
        }
        if let Some(url) = source_url.map(str::trim).filter(|s| !s.is_empty()) {
            let dest = quiet_md::escape_link_dest(url);
            out.push_str(&format!("原文：[{url}]({dest})\n\n"));
        }
        if cover_block.is_none() {
            out.push_str("（该页面没有封面图，请打开原文查看。）\n");
        }
    }
    (out, assets)
}

fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn capture_date(added_at: Option<&str>) -> Option<String> {
    let text = added_at?.trim();
    if text.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(text) {
        return Some(dt.format("%Y-%m-%d").to_string());
    }
    let head: String = text.chars().take(10).collect();
    if head.len() == 10 && head.as_bytes().get(4) == Some(&b'-') {
        return Some(head);
    }
    None
}

fn first_heading_level(markdown: &str) -> Option<usize> {
    let mut fence: Option<(char, usize)> = None;
    for line in markdown.lines() {
        if let Some((fch, flen)) = fence {
            if is_closing_fence(line, fch, flen) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(line) {
            fence = Some(opened);
            continue;
        }
        if let Some((level, _)) = quiet_md::heading_level(line) {
            return Some(level);
        }
    }
    None
}

/// 生成单图素材导出到 Quiet 的 Markdown 与图片资源。
pub(crate) fn quiet_markdown_image(
    original: &Path,
    title: &str,
    note: &str,
    source_url: Option<&str>,
) -> (String, Vec<PathBuf>) {
    let mut out = String::new();
    let mut assets = Vec::new();
    if let Some(url) = source_url.map(str::trim).filter(|s| !s.is_empty()) {
        let dest = quiet_md::escape_link_dest(url);
        out.push_str(&format!("> 来源：[{url}]({dest})\n\n"));
    }
    if original.is_file() {
        let abs = original.to_string_lossy().replace('\\', "/");
        let alt = sanitize_image_alt(title);
        out.push_str(&format!("![{alt}]({abs})\n\n"));
        assets.push(original.to_path_buf());
    }
    if !note.trim().is_empty() {
        out.push_str(&quiet_md::sanitize_quiet_block_text(note));
        out.push('\n');
    }
    (out, assets)
}

/// 面向 Quiet CLI 规范化 Markdown 中的图片语法：
/// - 同一行多张图片（如 `![](a.jpg) ![](b.jpg)`）拆分为独立段落，每张独占一行；
/// - 嵌套在链接里的图片（如 `[![alt](a.jpg)](https://...)`）解包为独立块级图片；
/// - 与文字同行或位于列表项里的图片提升为独立块级图片（避免 Quiet 把它当纯文本）；
/// - 去掉图片目标外层的 `<...>` 和可选标题，保留代码块与行内代码不变。
pub(crate) fn normalize_markdown_images_for_quiet(markdown: &str) -> String {
    let mut blocks: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;

    for raw_line in markdown.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some((fch, flen)) = fence {
            blocks.push(line.to_string());
            if is_closing_fence(line, fch, flen) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(line) {
            fence = Some(opened);
            blocks.push(line.to_string());
            continue;
        }

        if !line.contains("![") || is_pipe_table_row(line) {
            blocks.push(line.to_string());
            continue;
        }

        let segments = split_line_images_for_quiet(line);
        if segments.len() == 1 {
            if let LineSegment::Text(text) = &segments[0] {
                blocks.push(text.clone());
                continue;
            }
        }

        for (seg_idx, seg) in segments.into_iter().enumerate() {
            match seg {
                LineSegment::Text(text) => {
                    let trimmed = text.trim();
                    if trimmed.is_empty() || is_bare_block_prefix(trimmed) {
                        continue;
                    }
                    let piece = if seg_idx == 0 {
                        text.trim_end()
                    } else {
                        trimmed
                    };
                    push_separated_block(&mut blocks, piece);
                }
                LineSegment::Image { alt, dest } => {
                    let clean_alt = sanitize_image_alt(&alt);
                    push_separated_block(&mut blocks, &format!("![{clean_alt}]({dest})"));
                }
            }
        }
    }

    collapse_excess_blank_lines(blocks)
}

enum LineSegment {
    Text(String),
    Image { alt: String, dest: String },
}

fn push_separated_block(lines: &mut Vec<String>, block: &str) {
    if let Some(last) = lines.last() {
        if !last.trim().is_empty() {
            lines.push(String::new());
        }
    }
    lines.push(block.to_string());
    lines.push(String::new());
}

fn collapse_excess_blank_lines(lines: Vec<String>) -> String {
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut prev_blank = false;
    for line in lines {
        let blank = line.trim().is_empty();
        if blank {
            if !prev_blank && !out.is_empty() {
                out.push(String::new());
            }
            prev_blank = true;
        } else {
            out.push(line);
            prev_blank = false;
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out.join("\n")
}

fn sanitize_image_alt(alt: &str) -> String {
    alt.replace(['\r', '\n'], " ").trim().to_string()
}

fn opening_fence(line: &str) -> Option<(char, usize)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    // 列表里缩进 >= 4 空格的围栏代码块也要认出来，否则会破坏里面的图片语法示例。
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    let ch = *bytes.get(i)? as char;
    if ch != '`' && ch != '~' {
        return None;
    }
    let mut count = 0;
    while i + count < bytes.len() && bytes[i + count] as char == ch {
        count += 1;
    }
    if count < 3 {
        return None;
    }
    if ch == '`' && line[i + count..].contains('`') {
        return None;
    }
    Some((ch, count))
}

fn is_closing_fence(line: &str, ch: char, min_len: usize) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    let mut count = 0;
    while i + count < bytes.len() && bytes[i + count] as char == ch {
        count += 1;
    }
    count >= min_len && line[i + count..].trim().is_empty()
}

fn is_pipe_table_row(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with('|') && trimmed.ends_with('|') && trimmed.matches('|').count() >= 2
}

fn is_bare_block_prefix(trimmed: &str) -> bool {
    if matches!(trimmed, "-" | "*" | "+" | ">") {
        return true;
    }
    if let Some(num) = trimmed.strip_suffix('.').or_else(|| trimmed.strip_suffix(')')) {
        if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
            return true;
        }
    }
    false
}

fn split_line_images_for_quiet(line: &str) -> Vec<LineSegment> {
    let bytes = line.as_bytes();
    let mut out: Vec<LineSegment> = Vec::new();
    let mut text_start = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        // 跳过行内代码 span（`...`）
        if bytes[i] == b'`' {
            let mut ticks = 0;
            while i + ticks < bytes.len() && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            if let Some(end) = find_closing_backticks(line, i + ticks, ticks) {
                i = end;
                continue;
            }
            i += ticks;
            continue;
        }

        // 跳过反斜杠转义
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }

        // 1) 链接包图片：[![alt](img_dest)](link_dest)
        if bytes[i] == b'[' && bytes.get(i + 1) == Some(&b'!') && bytes.get(i + 2) == Some(&b'[') {
            if let Some((alt, dest, end)) = parse_linked_image(line, i) {
                if i > text_start {
                    out.push(LineSegment::Text(line[text_start..i].to_string()));
                }
                out.push(LineSegment::Image { alt, dest });
                i = end;
                text_start = i;
                continue;
            }
        }

        // 2) 普通图片：![alt](img_dest)
        if bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[') {
            if let Some((alt, dest, end)) = parse_markdown_image(line, i) {
                if i > text_start {
                    out.push(LineSegment::Text(line[text_start..i].to_string()));
                }
                out.push(LineSegment::Image { alt, dest });
                i = end;
                text_start = i;
                continue;
            }
        }

        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }

    if text_start < bytes.len() {
        out.push(LineSegment::Text(line[text_start..].to_string()));
    }
    if out.is_empty() {
        out.push(LineSegment::Text(String::new()));
    }
    out
}

fn find_closing_backticks(s: &str, from: usize, count: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let mut run = 0;
            while i + run < bytes.len() && bytes[i + run] == b'`' {
                run += 1;
            }
            if run == count {
                return Some(i + run);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

fn parse_linked_image(s: &str, start: usize) -> Option<(String, String, usize)> {
    let (alt, dest, img_end) = parse_markdown_image(s, start + 1)?;
    let bytes = s.as_bytes();
    // 允许图片和 `]` 之间有少量空白
    let mut j = img_end;
    while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
        j += 1;
    }
    if bytes.get(j) != Some(&b']') || bytes.get(j + 1) != Some(&b'(') {
        return None;
    }
    let close_link = find_matching_paren(s, j + 1)?;
    Some((alt, dest, close_link + 1))
}

fn parse_markdown_image(s: &str, start: usize) -> Option<(String, String, usize)> {
    let bytes = s.as_bytes();
    if bytes.get(start) != Some(&b'!') || bytes.get(start + 1) != Some(&b'[') {
        return None;
    }
    // 查找匹配的 `]`（支持 alt 内部嵌套 `[...]` 与反斜杠转义）
    let mut i = start + 2;
    let mut depth = 1usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if i + 1 < bytes.len() => i += 2,
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    if depth != 0 || bytes.get(i + 1) != Some(&b'(') {
        return None;
    }
    let alt = s[start + 2..i].to_string();
    let open_paren = i + 1;
    let close_paren = find_matching_paren(s, open_paren)?;
    let inner = s[open_paren + 1..close_paren].trim();
    let dest = extract_image_dest(inner)?;
    Some((alt, dest, close_paren + 1))
}

fn find_matching_paren(s: &str, open_paren: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.get(open_paren) != Some(&b'(') {
        return None;
    }
    let mut i = open_paren + 1;
    let mut depth = 1usize;
    let mut in_angle = false;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if in_angle {
            if b == b'>' {
                in_angle = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'<' if i == open_paren + 1 || s[open_paren + 1..i].trim().is_empty() => {
                in_angle = true;
            }
            b'"' | b'\'' => {
                // 仅当前面是空白时视为 Markdown 标题引号，避免路径中出现撇号误判
                if i > open_paren + 1 && matches!(bytes[i - 1], b' ' | b'\t') {
                    quote = Some(b);
                }
            }
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn extract_image_dest(inner: &str) -> Option<String> {
    if inner.is_empty() {
        return None;
    }
    if let Some(rest) = inner.strip_prefix('<') {
        let gt = rest.find('>')?;
        let dest = rest[..gt].trim();
        return (!dest.is_empty()).then(|| dest.to_string());
    }
    // 剥离末尾形如 ` "title"` 或 ` 'title'` 的可选 Markdown 图片标题
    let bytes = inner.as_bytes();
    let last = *bytes.last()?;
    if last == b'"' || last == b'\'' {
        let mut idx = bytes.len().saturating_sub(2);
        while idx > 0 {
            if bytes[idx] == last
                && bytes.get(idx.wrapping_sub(1)) != Some(&b'\\')
                && matches!(bytes[idx - 1], b' ' | b'\t')
            {
                let dest = inner[..idx].trim_end();
                if !dest.is_empty() {
                    return Some(dest.to_string());
                }
                break;
            }
            idx -= 1;
        }
    }
    Some(inner.to_string())
}

fn image_destinations(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    for event in Parser::new_ext(markdown, Options::all()) {
        if let Event::Start(Tag::Image { dest_url, .. }) = event {
            out.push(dest_url.to_string());
        }
    }
    out
}

fn image_src(dest: &str, asset_map: &HashMap<String, String>) -> String {
    let normalized = dest.replace('\\', "/");
    if let Some(name) = asset_map.get(&normalized) {
        return format!(".assets/{name}");
    }
    if let Some(name) = normalized
        .strip_prefix("files/")
        .and_then(|path| path.rsplit('/').next())
    {
        return format!(".assets/{name}");
    }
    dest.to_string()
}

fn escape_xml(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 视频占位链接的文字：扩展在正文里用 `[▶ 视频](页面 URL)` 标出视频原来的位置。
pub(crate) const VIDEO_PLACEHOLDER_TEXT: &str = "▶ 视频";
/// 附加进文章的视频在条目目录里的相对目录前缀。
pub(crate) const VIDEO_DIR_PREFIX: &str = "files/video/";
/// 插入到正文的图片相对条目目录的存放前缀。
pub(crate) const INLINE_DIR_PREFIX: &str = "files/inline/";
/// 视频显示名最多保留的字符数。
const VIDEO_NAME_MAX_CHARS: usize = 200;

/// 清洗视频显示名：去掉路径分隔符、Markdown/HTML 链接语法字符与控制字符，
/// 折叠空白并截断；清洗后为空时用「视频」。
pub(crate) fn sanitize_video_name(name: &str) -> String {
    let mut cleaned = String::with_capacity(name.len());
    for ch in name.chars() {
        let is_forbidden = matches!(ch, '/' | '\\' | '[' | ']' | '(' | ')' | '<' | '>' | '`');
        if is_forbidden {
            continue;
        }
        if ch.is_whitespace() || ch.is_control() {
            cleaned.push(' ');
            continue;
        }
        cleaned.push(ch);
    }
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated: String = collapsed.chars().take(VIDEO_NAME_MAX_CHARS).collect();
    let truncated = truncated.trim().to_string();
    if truncated.is_empty() {
        "视频".to_string()
    } else {
        truncated
    }
}

/// 一行视频链接：`[▶ name](rel)`；`name` 需已清洗。
pub(crate) fn video_link_line(name: &str, rel: &str) -> String {
    format!("[▶ {name}]({rel})")
}

/// 正文里一个计入 slot 编号的位置：占位链接或已替换的视频链接。
#[derive(Debug, Clone, PartialEq, Eq)]
enum VideoSlot {
    /// 还没附加视频的占位。
    Placeholder,
    /// 已附加视频，携带相对路径。
    Video(String),
}

/// 判断链接是否计入 slot：文字恰为占位文字且指向原页面，或指向 `files/video/` 且文字以 `▶ ` 开头。
fn classify_video_link(text: &str, dest: &str, page_url: &str) -> Option<VideoSlot> {
    let text = text.trim();
    let dest = dest.trim();
    let is_video_link = text.starts_with("▶ ") && dest.starts_with(VIDEO_DIR_PREFIX);
    if is_video_link {
        return Some(VideoSlot::Video(dest.to_string()));
    }
    if text != VIDEO_PLACEHOLDER_TEXT {
        return None;
    }
    let page_norm = normalize_url(Some(page_url));
    let dest_norm = normalize_url(Some(dest));
    let matches_page = if page_norm.is_empty() {
        dest.starts_with("http://") || dest.starts_with("https://")
    } else {
        dest_norm == page_norm
    };
    matches_page.then_some(VideoSlot::Placeholder)
}

/// 解析独占一行的 Markdown 链接 `[text](dest)`，返回 `(text, dest)`；`dest` 去掉尖括号。
fn parse_line_link(trimmed: &str) -> Option<(&str, &str)> {
    let rest = trimmed.strip_prefix('[')?;
    let split = rest.find("](")?;
    let text = &rest[..split];
    let dest = rest[split + 2..].strip_suffix(')')?;
    let dest = dest
        .strip_prefix('<')
        .and_then(|inner| inner.strip_suffix('>'))
        .unwrap_or(dest);
    Some((text, dest))
}

/// 按顺序列出 Markdown 里计入 slot 的行：`(行号, 种类)`；跳过代码块。
fn markdown_video_slots(lines: &[&str], page_url: &str) -> Vec<(usize, VideoSlot)> {
    let mut slots = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for (index, line) in lines.iter().enumerate() {
        if let Some((ch, len)) = fence {
            if is_closing_fence(line, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some(open) = opening_fence(line) {
            fence = Some(open);
            continue;
        }
        let Some((text, dest)) = parse_line_link(line.trim()) else {
            continue;
        };
        if let Some(slot) = classify_video_link(text, dest, page_url) {
            slots.push((index, slot));
        }
    }
    slots
}

/// Markdown 里第 `slot` 个位置是否还是未附加视频的占位。
pub(crate) fn markdown_slot_is_placeholder(markdown: &str, page_url: &str, slot: u32) -> bool {
    let lines: Vec<&str> = markdown.lines().collect();
    markdown_video_slots(&lines, page_url)
        .get(slot as usize)
        .is_some_and(|(_, kind)| *kind == VideoSlot::Placeholder)
}

/// Markdown 里是否已有指向 `rel` 的视频链接行。
pub(crate) fn markdown_has_video(markdown: &str, page_url: &str, rel: &str) -> bool {
    let lines: Vec<&str> = markdown.lines().collect();
    markdown_video_slots(&lines, page_url)
        .iter()
        .any(|(_, kind)| matches!(kind, VideoSlot::Video(found) if found == rel))
}

/// 把 Markdown 第 `slot` 个视频占位行换成视频链接；`slot` 为空、越界或该位置已有视频时追加到文末。
pub(crate) fn attach_video_markdown(
    markdown: &str,
    page_url: &str,
    slot: Option<u32>,
    name: &str,
    rel: &str,
) -> String {
    let link = video_link_line(name, rel);
    let lines: Vec<&str> = markdown.lines().collect();
    // 没给 slot 时一定追加到文末，不必扫描占位。
    let target = slot.and_then(|slot| {
        markdown_video_slots(&lines, page_url)
            .get(slot as usize)
            .filter(|(_, kind)| *kind == VideoSlot::Placeholder)
            .map(|(index, _)| *index)
    });
    let Some(target) = target else {
        let body = markdown.trim_end();
        if body.is_empty() {
            return format!("{link}\n");
        }
        return format!("{body}\n\n{link}\n");
    };
    let mut out: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
    let original = lines[target];
    let indent = &original[..original.len() - original.trim_start().len()];
    out[target] = format!("{indent}{link}");
    let mut joined = out.join("\n");
    if markdown.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

/// HTML 里一个 `<a ...>inner</a>` 的字节范围与解出的 href、文字。
struct HtmlAnchor {
    start: usize,
    end: usize,
    href: String,
    text: String,
}

/// 找到标签结束的 `>`（跳过引号里的 `>`），返回其后一位。
fn tag_end(html: &str, from: usize) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (offset, ch) in html[from..].char_indices() {
        match (quote, ch) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(ch),
            (None, '>') => return Some(from + offset + 1),
            _ => {}
        }
    }
    None
}

/// 从开始标签文本里取 `href` 属性值（未解码）。
fn tag_href(tag: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut search = 0;
    while let Some(found) = lower[search..].find("href") {
        let at = search + found;
        search = at + 4;
        let preceded_by_space = lower[..at]
            .chars()
            .last()
            .is_some_and(|c| c.is_ascii_whitespace());
        if !preceded_by_space {
            continue;
        }
        let rest = tag[at + 4..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            let value: String = rest
                .chars()
                .take_while(|c| !c.is_ascii_whitespace() && *c != '>')
                .collect();
            return Some(value);
        };
        let inner = &rest[1..];
        let close = inner.find(quote)?;
        return Some(inner[..close].to_string());
    }
    None
}

/// 解码 HTML 里常见的字符实体。
fn decode_html_entities(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

/// 在已转小写的 `lower` 里从 `from` 起找下一个 `<a` 开始标签（排除 `<abbr>` 等），返回其字节位置。
fn find_anchor_open(lower: &str, from: usize) -> Option<usize> {
    let mut cursor = from;
    while let Some(found) = lower[cursor..].find("<a") {
        let start = cursor + found;
        cursor = start + 2;
        let next = lower[cursor..].chars().next();
        let is_anchor_tag = next.is_some_and(|c| c.is_ascii_whitespace() || c == '>');
        if is_anchor_tag {
            return Some(start);
        }
    }
    None
}

/// 顺序列出 HTML 里所有 `<a>` 元素；`<a>` 嵌套时只计最内层（外层被跳过）。
fn html_anchors(html: &str) -> Vec<HtmlAnchor> {
    let mut anchors = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut cursor = 0;
    while let Some(start) = find_anchor_open(&lower, cursor) {
        cursor = start + 2;
        let Some(open_end) = tag_end(html, cursor) else {
            break;
        };
        let Some(close) = lower[open_end..].find("</a>") else {
            break;
        };
        let inner_end = open_end + close;
        // 本层 `</a>` 之前又出现 `<a`：以内层为准，从内层重新开始
        if let Some(nested) = find_anchor_open(&lower[..inner_end], open_end) {
            cursor = nested;
            continue;
        }
        let end = inner_end + "</a>".len();
        let href = tag_href(&html[start..open_end])
            .map(|value| decode_html_entities(&value))
            .unwrap_or_default();
        let text = decode_html_entities(&html[open_end..inner_end]);
        anchors.push(HtmlAnchor {
            start,
            end,
            href,
            text,
        });
        cursor = end;
    }
    anchors
}

/// 把快照 HTML 第 `slot` 个视频占位链接换成视频链接；编号规则与 Markdown 相同，
/// `slot` 为空、越界或该位置已有视频时在末尾追加一段。
pub(crate) fn attach_video_html(
    html: &str,
    page_url: &str,
    slot: Option<u32>,
    name: &str,
    rel: &str,
) -> String {
    let anchor = format!("<a href=\"{}\">▶ {}</a>", escape_xml(rel), escape_xml(name));
    // 没给 slot 时一定追加到末尾，不必扫描链接。
    let target = slot.and_then(|slot| {
        html_anchors(html)
            .into_iter()
            .filter_map(|found| {
                let kind = classify_video_link(&found.text, &found.href, page_url)?;
                Some((found, kind))
            })
            .nth(slot as usize)
            .filter(|(_, kind)| *kind == VideoSlot::Placeholder)
            .map(|(found, _)| (found.start, found.end))
    });
    let Some((start, end)) = target else {
        let body = html.trim_end();
        return format!("{body}\n<p>{anchor}</p>\n");
    };
    format!("{}{anchor}{}", &html[..start], &html[end..])
}

/// 正文里的一行：`start` 为行首字节偏移，`end` 为行内容结束处（不含 `\n` / `\r\n`）。
struct LineSpan<'a> {
    start: usize,
    end: usize,
    text: &'a str,
}

/// 按行切分并记下字节偏移；兼容 `\r\n` 与末行没有换行。
fn line_spans(markdown: &str) -> Vec<LineSpan<'_>> {
    let mut out = Vec::new();
    let mut pos = 0;
    for raw in markdown.split_inclusive('\n') {
        let content = raw.strip_suffix('\n').unwrap_or(raw);
        let content = content.strip_suffix('\r').unwrap_or(content);
        out.push(LineSpan {
            start: pos,
            end: pos + content.len(),
            text: content,
        });
        pos += raw.len();
    }
    out
}

/// 一个 Markdown 块：`start` 为首行行首，`end` 为末行内容结束处（不含换行）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BlockSpan {
    start: usize,
    end: usize,
}

/// 列表项行：`- ` / `* ` / `+ ` / `1. ` / `1) ` 开头（允许前导空白），或只有标记本身。
fn is_list_item_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    for marker in ['-', '*', '+'] {
        let Some(rest) = trimmed.strip_prefix(marker) else {
            continue;
        };
        if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
            return true;
        }
    }
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    let has_number = (1..=9).contains(&digits);
    if !has_number {
        return false;
    }
    let rest = &trimmed[digits..];
    let Some(after) = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')')) else {
        return false;
    };
    after.is_empty() || after.starts_with(' ') || after.starts_with('\t')
}

/// 缩进行（至少两个空格或一个制表符），在列表之后视为列表项的续行。
fn is_indented_line(line: &str) -> bool {
    line.starts_with("  ") || line.starts_with('\t')
}

/// 按空行切分 Markdown 块：代码块内的空行不切；被空行隔开的列表项与其缩进续段合成一个块，
/// 表格本身没有空行，天然是一个块。
fn markdown_blocks(markdown: &str) -> Vec<BlockSpan> {
    let mut raw: Vec<(BlockSpan, &str)> = Vec::new();
    let mut current: Option<(BlockSpan, &str)> = None;
    let mut fence: Option<(char, usize)> = None;
    for line in line_spans(markdown) {
        if let Some((ch, len)) = fence {
            if let Some((span, _)) = current.as_mut() {
                span.end = line.end;
            }
            if is_closing_fence(line.text, ch, len) {
                fence = None;
            }
            continue;
        }
        if line.text.trim().is_empty() {
            if let Some(block) = current.take() {
                raw.push(block);
            }
            continue;
        }
        match current.as_mut() {
            Some((span, _)) => span.end = line.end,
            None => {
                current = Some((
                    BlockSpan {
                        start: line.start,
                        end: line.end,
                    },
                    line.text,
                ));
            }
        }
        if let Some(open) = opening_fence(line.text) {
            fence = Some(open);
        }
    }
    if let Some(block) = current.take() {
        raw.push(block);
    }

    let mut merged: Vec<(BlockSpan, bool)> = Vec::new();
    for (span, first_line) in raw {
        let starts_list = is_list_item_line(first_line);
        let continues_list = starts_list || is_indented_line(first_line);
        if let Some((last, last_is_list)) = merged.last_mut() {
            if *last_is_list && continues_list {
                last.end = span.end;
                continue;
            }
        }
        merged.push((span, starts_list));
    }
    merged.into_iter().map(|(span, _)| span).collect()
}

/// 正文使用的换行符：出现过 `\r\n` 就沿用 `\r\n`。
fn markdown_newline(markdown: &str) -> &'static str {
    if markdown.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// 把待插入内容整理成一个块：统一换行为正文的换行符，去掉首尾空行；全空返回 `None`。
pub(crate) fn normalize_insert_block(block: &str, markdown: &str) -> Option<String> {
    let unified = block.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = unified.split('\n').collect();
    let first = lines.iter().position(|line| !line.trim().is_empty())?;
    let last = lines.iter().rposition(|line| !line.trim().is_empty())?;
    Some(lines[first..=last].join(markdown_newline(markdown)))
}

/// 插入点：某个块之前、最后一个块之后，或正文没有任何块。
enum InsertAnchor {
    BeforeBlock(usize),
    AfterLast,
    Empty,
}

fn resolve_insert_anchor(blocks: &[BlockSpan], position: InsertPosition) -> InsertAnchor {
    if blocks.is_empty() {
        return InsertAnchor::Empty;
    }
    match position {
        InsertPosition::End => InsertAnchor::AfterLast,
        InsertPosition::Before(offset) => {
            // 包含偏移的块；偏移落在块间空行里时取其后的块。
            match blocks.iter().position(|block| block.end >= offset) {
                Some(index) => InsertAnchor::BeforeBlock(index),
                None => InsertAnchor::AfterLast,
            }
        }
        InsertPosition::After(offset) => {
            // 包含偏移的块；偏移恰在块首或落在空行里时取其前的块。
            let index = blocks
                .iter()
                .rposition(|block| block.start < offset)
                .unwrap_or(0);
            // 「某块之后」统一写成「下一块之前」，删除时的分隔空行判定只需两种形态。
            if index + 1 < blocks.len() {
                InsertAnchor::BeforeBlock(index + 1)
            } else {
                InsertAnchor::AfterLast
            }
        }
    }
}

/// 往 Markdown 插入一个独立块，返回 `(新正文, 插入点字节偏移, 插入字节数, 块起点字节偏移)`。
///
/// `block` 应先经 [`normalize_insert_block`] 整理。插入块与相邻块之间恰好一个空行；
/// 选区落在代码块、表格或列表里时插到整块之外。插入的字节为 `new[offset..offset + len]`，
/// 其中块本身从「块起点」开始（插在最后一块之后时，前面还有分隔空行）。
pub(crate) fn insert_block_markdown(
    markdown: &str,
    position: InsertPosition,
    block: &str,
) -> (String, usize, usize, usize) {
    let nl = markdown_newline(markdown);
    let blocks = markdown_blocks(markdown);
    let (offset, inserted, block_start) = match resolve_insert_anchor(&blocks, position) {
        InsertAnchor::BeforeBlock(index) => {
            let offset = blocks[index].start;
            (offset, format!("{block}{nl}{nl}"), offset)
        }
        InsertAnchor::AfterLast => {
            let offset = blocks[blocks.len() - 1].end;
            (offset, format!("{nl}{nl}{block}"), offset + 2 * nl.len())
        }
        InsertAnchor::Empty if markdown.is_empty() => (0, format!("{block}{nl}"), 0),
        InsertAnchor::Empty => (0, format!("{block}{nl}{nl}"), 0),
    };
    let mut out = String::with_capacity(markdown.len() + inserted.len());
    out.push_str(&markdown[..offset]);
    out.push_str(&inserted);
    out.push_str(&markdown[offset..]);
    (out, offset, inserted.len(), block_start)
}

/// 去掉位置 `pos`（须是行首）之前的一个换行，返回去掉后的位置。
fn strip_newline_before(markdown: &str, pos: usize) -> usize {
    let before = &markdown[..pos];
    if before.ends_with("\r\n") {
        pos - 2
    } else if before.ends_with('\n') {
        pos - 1
    } else {
        pos
    }
}

/// 跳过位置 `pos`（须是行尾）之后的一个换行，返回跳过后的位置。
fn skip_newline_after(markdown: &str, pos: usize) -> usize {
    let rest = &markdown[pos..];
    if rest.starts_with("\r\n") {
        pos + 2
    } else if rest.starts_with('\n') {
        pos + 1
    } else {
        pos
    }
}

/// `pos` 是行首且前一行为空行（或 `pos` 就在文首）；`pos` 不在行首时返回 false。
fn previous_line_blank(markdown: &str, pos: usize) -> bool {
    if pos == 0 {
        return true;
    }
    let line_end = strip_newline_before(markdown, pos);
    if line_end == pos {
        return false;
    }
    let line_start = markdown[..line_end].rfind('\n').map_or(0, |i| i + 1);
    markdown[line_start..line_end].trim().is_empty()
}

/// `pos` 是行尾且后一行为空行（或 `pos` 就是文末）；`pos` 不在行尾时返回 false。
fn next_line_blank(markdown: &str, pos: usize) -> bool {
    if pos == markdown.len() {
        return true;
    }
    let line_start = skip_newline_after(markdown, pos);
    if line_start == pos {
        return false;
    }
    let line_end = markdown[line_start..]
        .find('\n')
        .map_or(markdown.len(), |i| line_start + i);
    markdown[line_start..line_end].trim().is_empty()
}

/// 正文里作为独立块出现的 `block` 的起点，按与 `hint` 的距离从近到远取第一个。
fn find_standalone_block(markdown: &str, block: &str, hint: usize) -> Option<usize> {
    if block.is_empty() {
        return None;
    }
    markdown
        .match_indices(block)
        .map(|(start, _)| start)
        .filter(|&start| {
            // 两个判定都已包含「匹配独占整行」：不在行首 / 行尾时各自返回 false。
            let blank_before = previous_line_blank(markdown, start);
            let blank_after = next_line_blank(markdown, start + block.len());
            blank_before && blank_after
        })
        .min_by_key(|&start| start.abs_diff(hint))
}

/// 从 Markdown 删掉一个由 [`insert_block_markdown`] 插入的块及其分隔空行，
/// 返回 `(新正文, 删除起点字节偏移, 删除字节数)`；找不到独立成块的匹配时返回 `None`。
///
/// 正文有多处相同的块时取起点离 `hint` 最近的一处。
pub(crate) fn remove_block_markdown(
    markdown: &str,
    block: &str,
    hint: usize,
) -> Option<(String, usize, usize)> {
    let start = find_standalone_block(markdown, block, hint)?;
    let end = start + block.len();
    let has_content_after = !markdown[end..].trim().is_empty();
    let (cut_start, cut_end) = if has_content_after || start == 0 {
        // 插在某块之前（或空正文）：块后跟着换行与一个空行。
        let line_start = skip_newline_after(markdown, end);
        let next_end = markdown[line_start..]
            .find('\n')
            .map(|i| line_start + i + 1);
        let blank_line_follows = line_start > end
            && next_end.is_some_and(|next| markdown[line_start..next].trim().is_empty());
        let cut_end = match next_end {
            Some(next) if blank_line_follows => next,
            _ => line_start,
        };
        (start, cut_end)
    } else {
        // 插在最后一块之后：块前是上一块的换行与一个空行。
        let blank_end = strip_newline_before(markdown, start);
        let blank_start = markdown[..blank_end].rfind('\n').map_or(0, |i| i + 1);
        (strip_newline_before(markdown, blank_start), end)
    };
    let mut out = String::with_capacity(markdown.len() - (cut_end - cut_start));
    out.push_str(&markdown[..cut_start]);
    out.push_str(&markdown[cut_end..]);
    Some((out, cut_start, cut_end - cut_start))
}

/// 在 `offset` 处插入 `len` 字节后的新偏移：插入点及之后的位置右移。
pub(crate) fn shift_offset_for_insert(pos: usize, offset: usize, len: usize) -> usize {
    if pos >= offset { pos + len } else { pos }
}

/// 删掉 `[offset, offset + len)` 后的新偏移：删除区之后左移，落在区内的收到 `offset`。
pub(crate) fn shift_offset_for_removal(pos: usize, offset: usize, len: usize) -> usize {
    let cut_end = offset + len;
    if pos >= cut_end {
        pos - len
    } else if pos > offset {
        offset
    } else {
        pos
    }
}

/// 插入后平移高亮：起点在插入点及之后的整体右移；跨过插入点的只移终点。
pub(crate) fn shift_highlights_for_insert(
    highlights: &mut [crate::api::Highlight],
    offset: usize,
    len: usize,
) {
    for hl in highlights {
        if hl.start >= offset {
            hl.start += len;
            hl.end += len;
        } else if hl.end > offset {
            hl.end += len;
        }
    }
}

/// 删除后逆向平移高亮；完全落在删除区内的高亮（标在插入内容上的）一并丢弃。
pub(crate) fn shift_highlights_for_removal(
    highlights: &mut Vec<crate::api::Highlight>,
    offset: usize,
    len: usize,
) {
    let cut_end = offset + len;
    highlights.retain(|hl| {
        let inside_removed = hl.start >= offset && hl.end <= cut_end;
        !inside_removed
    });
    for hl in highlights.iter_mut() {
        hl.start = shift_offset_for_removal(hl.start, offset, len);
        hl.end = shift_offset_for_removal(hl.end, offset, len);
    }
}

#[cfg(test)]
mod insert_block_tests {
    use super::*;
    use crate::api::Highlight;

    fn hl(id: &str, start: usize, end: usize) -> Highlight {
        Highlight {
            id: id.to_string(),
            start,
            end,
            quote: String::new(),
            color: "yellow".to_string(),
            note: String::new(),
            created_at: 0,
        }
    }

    fn at(markdown: &str, needle: &str) -> usize {
        markdown.find(needle).expect("needle present")
    }

    /// 插入后再删除，正文与高亮都应逐字节复原。
    fn assert_round_trip(markdown: &str, position: InsertPosition, block: &str) -> String {
        let block = normalize_insert_block(block, markdown).expect("non-empty block");
        let (inserted, offset, len, block_start) =
            insert_block_markdown(markdown, position, &block);
        assert_eq!(inserted.len(), markdown.len() + len);
        assert!(inserted[block_start..].starts_with(&block), "块起点应指向块本身");
        let (restored, cut, cut_len) =
            remove_block_markdown(&inserted, &block, offset).expect("block found");
        assert_eq!(restored, markdown, "删除后应逐字节复原");
        assert_eq!((cut, cut_len), (offset, len), "删除区间应与插入区间一致");
        inserted
    }

    #[test]
    fn inserts_before_block_containing_selection_start() {
        let md = "# 标题\n\n第一段文字。\n\n第二段文字。\n";
        let got = assert_round_trip(md, InsertPosition::Before(at(md, "一段") + 3), "新段落");
        assert_eq!(got, "# 标题\n\n新段落\n\n第一段文字。\n\n第二段文字。\n");
    }

    #[test]
    fn inserts_after_block_containing_selection_end() {
        let md = "# 标题\n\n第一段文字。\n\n第二段文字。\n";
        let got = assert_round_trip(md, InsertPosition::After(at(md, "文字。") + 3), "新段落");
        assert_eq!(got, "# 标题\n\n第一段文字。\n\n新段落\n\n第二段文字。\n");
    }

    #[test]
    fn inserts_at_end_of_file() {
        let md = "第一段\n\n第二段\n";
        let got = assert_round_trip(md, InsertPosition::End, "![](files/inline/a.png)");
        assert_eq!(got, "第一段\n\n第二段\n\n![](files/inline/a.png)\n");
    }

    #[test]
    fn after_last_block_without_trailing_newline() {
        let md = "第一段\n\n第二段";
        let got = assert_round_trip(md, InsertPosition::After(md.len()), "尾巴");
        assert_eq!(got, "第一段\n\n第二段\n\n尾巴");
    }

    #[test]
    fn before_first_block_at_start_of_file() {
        let md = "第一段\n\n第二段\n";
        let got = assert_round_trip(md, InsertPosition::Before(0), "开头");
        assert_eq!(got, "开头\n\n第一段\n\n第二段\n");
    }

    #[test]
    fn after_selection_end_at_next_block_start_uses_previous_block() {
        let md = "第一段\n\n第二段\n";
        let got = assert_round_trip(md, InsertPosition::After(at(md, "第二段")), "中间");
        assert_eq!(got, "第一段\n\n中间\n\n第二段\n");
    }

    #[test]
    fn selection_inside_code_fence_inserts_outside_whole_fence() {
        let md = "前文\n\n```rust\nfn a() {}\n\nfn b() {}\n```\n\n后文\n";
        let inside = at(md, "fn b");
        let after = assert_round_trip(md, InsertPosition::After(inside), "插入");
        assert_eq!(
            after,
            "前文\n\n```rust\nfn a() {}\n\nfn b() {}\n```\n\n插入\n\n后文\n"
        );
        let before = assert_round_trip(md, InsertPosition::Before(inside), "插入");
        assert_eq!(
            before,
            "前文\n\n插入\n\n```rust\nfn a() {}\n\nfn b() {}\n```\n\n后文\n"
        );
    }

    #[test]
    fn selection_inside_table_inserts_outside_whole_table() {
        let md = "前文\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\n后文\n";
        let inside = at(md, "| 1");
        let after = assert_round_trip(md, InsertPosition::After(inside + 2), "插入");
        assert_eq!(
            after,
            "前文\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\n插入\n\n后文\n"
        );
        let before = assert_round_trip(md, InsertPosition::Before(inside), "插入");
        assert_eq!(
            before,
            "前文\n\n插入\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\n后文\n"
        );
    }

    #[test]
    fn selection_inside_loose_list_inserts_outside_whole_list() {
        let md = "前文\n\n- 第一项\n\n- 第二项\n\n  续段\n\n1. 有序\n\n后文\n";
        let inside = at(md, "第二项");
        let after = assert_round_trip(md, InsertPosition::After(inside + 3), "插入");
        assert_eq!(
            after,
            "前文\n\n- 第一项\n\n- 第二项\n\n  续段\n\n1. 有序\n\n插入\n\n后文\n"
        );
        let before = assert_round_trip(md, InsertPosition::Before(inside), "插入");
        assert_eq!(
            before,
            "前文\n\n插入\n\n- 第一项\n\n- 第二项\n\n  续段\n\n1. 有序\n\n后文\n"
        );
    }

    #[test]
    fn crlf_document_keeps_crlf() {
        let md = "第一段\r\n\r\n第二段\r\n";
        let got = assert_round_trip(md, InsertPosition::After(at(md, "第一段")), "多行\n文字");
        assert_eq!(got, "第一段\r\n\r\n多行\r\n文字\r\n\r\n第二段\r\n");
        let end = assert_round_trip(md, InsertPosition::End, "尾巴");
        assert_eq!(end, "第一段\r\n\r\n第二段\r\n\r\n尾巴\r\n");
    }

    #[test]
    fn empty_and_blank_documents() {
        assert_eq!(assert_round_trip("", InsertPosition::End, "唯一"), "唯一\n");
        assert_eq!(
            assert_round_trip("  \n", InsertPosition::Before(0), "唯一"),
            "唯一\n\n  \n"
        );
    }

    #[test]
    fn extra_blank_lines_are_not_multiplied() {
        let md = "第一段\n\n\n第二段\n";
        let got = assert_round_trip(md, InsertPosition::Before(at(md, "第二段")), "插入");
        assert_eq!(got, "第一段\n\n\n插入\n\n第二段\n");
    }

    #[test]
    fn normalize_trims_blank_edges_and_rejects_empty() {
        assert_eq!(
            normalize_insert_block("\n  \n**粗体**\n\n第二行\n\n", "x\n").as_deref(),
            Some("**粗体**\n\n第二行")
        );
        assert_eq!(normalize_insert_block(" \n\t\n", "x\n"), None);
    }

    #[test]
    fn remove_picks_copy_closest_to_hint() {
        let md = "A\n\nB\n\nC\n";
        let block = "![](files/inline/a.png)";
        let (once, first_offset, _, _) =
            insert_block_markdown(md, InsertPosition::Before(at(md, "B")), block);
        let (twice, second_offset, _, _) =
            insert_block_markdown(&once, InsertPosition::Before(at(&once, "C")), block);
        let (after_remove, _, _) =
            remove_block_markdown(&twice, block, second_offset).expect("found");
        assert_eq!(after_remove, once);
        let (first_removed, _, _) =
            remove_block_markdown(&twice, block, first_offset).expect("found");
        assert_eq!(first_removed, "A\n\nB\n\n![](files/inline/a.png)\n\nC\n");
    }

    #[test]
    fn remove_ignores_text_that_is_not_a_standalone_block() {
        let md = "前文 插入 后文\n";
        assert!(remove_block_markdown(md, "插入", 0).is_none());
    }

    #[test]
    fn highlights_shift_on_insert_and_restore_on_remove() {
        let md = "第一段文字。\n\n第二段文字。\n\n第三段。\n";
        let first = at(md, "第一段");
        let second = at(md, "第二段");
        let third = at(md, "第三段");
        let original = vec![
            hl("before", first, first + 6),
            hl("after", second, second + 6),
            hl("spanning", first + 3, third + 3),
            hl("tail", third, third + 6),
        ];
        let block = "插入的文字";
        let (inserted, offset, len, _) =
            insert_block_markdown(md, InsertPosition::Before(second), block);
        let mut shifted = original.clone();
        shift_highlights_for_insert(&mut shifted, offset, len);
        assert_eq!(shifted[0], original[0], "插入点之前的高亮不动");
        assert_eq!(shifted[1].start, original[1].start + len);
        assert_eq!(shifted[2].start, original[2].start);
        assert_eq!(shifted[2].end, original[2].end + len);
        assert_eq!(&inserted[shifted[1].start..shifted[1].end], "第二");
        assert_eq!(&inserted[shifted[3].start..shifted[3].end], "第三");

        // 标在插入内容上的新高亮，删除时随块丢弃。
        let on_block = at(&inserted, block);
        shifted.push(hl("on-insert", on_block, on_block + 6));
        let (restored, cut, cut_len) =
            remove_block_markdown(&inserted, block, offset).expect("found");
        shift_highlights_for_removal(&mut shifted, cut, cut_len);
        assert_eq!(restored, md);
        assert_eq!(shifted, original, "删除后高亮完全复原");
    }

    #[test]
    fn highlight_ending_at_insert_point_does_not_grow() {
        let md = "第一段\n\n第二段\n";
        let second = at(md, "第二段");
        let mut highlights = vec![hl("through-blank", 0, second)];
        let (_, offset, len, _) = insert_block_markdown(md, InsertPosition::Before(second), "X");
        shift_highlights_for_insert(&mut highlights, offset, len);
        assert_eq!((highlights[0].start, highlights[0].end), (0, second));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_only_real_image_destinations() {
        let mut mapping = HashMap::new();
        mapping.insert(
            "files/inline/a.png".to_string(),
            "/lib/files/inline/a.png".to_string(),
        );
        mapping.insert(
            "https://cdn.example.com/b.png".to_string(),
            "/lib/files/inline/b.png".to_string(),
        );
        let md = concat!(
            "![](files/inline/a.png)\n\n",
            "`![](files/inline/a.png)`\n\n",
            "\\![](files/inline/a.png)\n\n",
            "[x](files/inline/a.png)\n\n",
            "![b](https://cdn.example.com/b.png)\n",
            "```md\n![](files/inline/a.png)\n```\n"
        );
        let got = rewrite_markdown_urls(md, &mapping);
        assert!(got.starts_with("![](/lib/files/inline/a.png)"), "{got}");
        assert!(got.contains("`![](files/inline/a.png)`"), "{got}");
        assert!(got.contains("\\![](files/inline/a.png)"), "{got}");
        assert!(got.contains("[x](files/inline/a.png)"), "普通超链接不改：{got}");
        assert!(got.contains("![b](/lib/files/inline/b.png)"), "{got}");
        assert!(got.contains("```md\n![](files/inline/a.png)\n```"), "{got}");
    }

    #[test]
    fn splits_multiple_images_on_same_line() {
        let md = "前文\n\n![](/tmp/a.jpg) ![](/tmp/b.jpg) ![](/tmp/c.gif)\n\n后文";
        let got = normalize_markdown_images_for_quiet(md);
        assert_eq!(
            got,
            "前文\n\n![](/tmp/a.jpg)\n\n![](/tmp/b.jpg)\n\n![](/tmp/c.gif)\n\n后文"
        );
    }

    #[test]
    fn unwraps_linked_images_and_strips_titles_and_angles() {
        let md = "[![Logo](</Users/my lib/a.png> \"标题\")](https://example.com/path_(1)) [![B](/tmp/b.jpg 't')](https://b.com)";
        let got = normalize_markdown_images_for_quiet(md);
        assert_eq!(got, "![Logo](/Users/my lib/a.png)\n\n![B](/tmp/b.jpg)");
    }

    #[test]
    fn splits_inline_and_list_images_cleanly() {
        let md = "如图 ![示意](/tmp/fig.png) 所示\n- ![](/tmp/item.png)\n- 说明 ![](/tmp/item2.png)";
        let got = normalize_markdown_images_for_quiet(md);
        assert_eq!(
            got,
            "如图\n\n![示意](/tmp/fig.png)\n\n所示\n\n![](/tmp/item.png)\n\n- 说明\n\n![](/tmp/item2.png)"
        );
    }

    #[test]
    fn preserves_code_blocks_inline_code_and_tables() {
        let md = "```md\n![](code1.jpg) ![](code2.jpg)\n```\n\n行内代码 `![](inline.jpg)` 保持不变\n\n| 列1 | 列2 |\n| --- | --- |\n| ![](t.jpg) | 文本 |";
        let got = normalize_markdown_images_for_quiet(md);
        assert_eq!(got, md);
    }

    #[test]
    fn keeps_images_inside_list_indented_code_fences() {
        let md = "1. 步骤：\n\n    ```md\n    ![](/tmp/a.jpg) ![](/tmp/b.jpg)\n    ```\n\n后文";
        assert_eq!(normalize_markdown_images_for_quiet(md), md);
    }

    #[test]
    fn handles_spaces_and_parens_in_local_paths() {
        let md = "![图1](/Users/fullstop/My Library/pic (1).jpg) ![图2](/Users/fullstop/My Library/pic (2).png \"caption\")";
        let got = normalize_markdown_images_for_quiet(md);
        assert_eq!(
            got,
            "![图1](/Users/fullstop/My Library/pic (1).jpg)\n\n![图2](/Users/fullstop/My Library/pic (2).png)"
        );
    }
}

#[cfg(test)]
mod video_slot_tests {
    use super::{
        attach_video_html, attach_video_markdown, markdown_has_video, markdown_slot_is_placeholder,
        sanitize_video_name,
    };

    const PAGE: &str = "https://example.com/post";

    fn sample_markdown() -> String {
        format!(
            "# 标题\n\n[▶ 视频]({PAGE})\n\n```\n[▶ 视频]({PAGE})\n```\n\n  [▶ 视频](<{PAGE}#x>)\n\n[▶ 视频](https://other.com/)\n"
        )
    }

    #[test]
    fn markdown_slot_replaces_nth_placeholder_and_keeps_indent() {
        let got = attach_video_markdown(
            &sample_markdown(),
            PAGE,
            Some(1),
            "b.mp4",
            "files/video/bbbbbbbb.mp4",
        );
        let lines: Vec<&str> = got.lines().collect();
        assert_eq!(lines[2], format!("[▶ 视频]({PAGE})"));
        assert_eq!(lines[5], format!("[▶ 视频]({PAGE})"), "代码块里的不算占位");
        assert_eq!(lines[8], "  [▶ b.mp4](files/video/bbbbbbbb.mp4)");
        assert_eq!(
            lines[10], "[▶ 视频](https://other.com/)",
            "别的页面链接不算占位"
        );
    }

    #[test]
    fn markdown_slot_one_then_zero_keeps_numbering() {
        let first = attach_video_markdown(
            &sample_markdown(),
            PAGE,
            Some(1),
            "b.mp4",
            "files/video/bbbbbbbb.mp4",
        );
        let second =
            attach_video_markdown(&first, PAGE, Some(0), "a.mp4", "files/video/aaaaaaaa.mp4");
        let lines: Vec<&str> = second.lines().collect();
        assert_eq!(lines[2], "[▶ a.mp4](files/video/aaaaaaaa.mp4)");
        assert_eq!(lines[8], "  [▶ b.mp4](files/video/bbbbbbbb.mp4)");
        assert!(markdown_has_video(
            &second,
            PAGE,
            "files/video/aaaaaaaa.mp4"
        ));
        assert!(markdown_has_video(
            &second,
            PAGE,
            "files/video/bbbbbbbb.mp4"
        ));
        assert!(!markdown_slot_is_placeholder(&second, PAGE, 0));
        assert!(markdown_slot_is_placeholder(&first, PAGE, 0));
    }

    #[test]
    fn markdown_without_slot_or_out_of_range_appends() {
        let md = "正文\n";
        let got = attach_video_markdown(md, PAGE, None, "a.mp4", "files/video/aaaaaaaa.mp4");
        assert_eq!(got, "正文\n\n[▶ a.mp4](files/video/aaaaaaaa.mp4)\n");
        let got = attach_video_markdown(
            &sample_markdown(),
            PAGE,
            Some(5),
            "a.mp4",
            "files/video/aaaaaaaa.mp4",
        );
        assert!(
            got.ends_with("\n\n[▶ a.mp4](files/video/aaaaaaaa.mp4)\n"),
            "{got}"
        );
        assert_eq!(got.matches("▶ 视频").count(), 4);
    }

    #[test]
    fn html_slot_replaces_nth_placeholder_anchor() {
        let html = format!(
            "<p><a href=\"{PAGE}\" rel=\"noopener noreferrer\">▶ 视频</a></p><p><a href=\"https://other.com/\">▶ 视频</a></p><p><a href=\"{PAGE}#v\" title=\"a > b\">▶ 视频</a></p>"
        );
        let got = attach_video_html(&html, PAGE, Some(1), "x&y.mp4", "files/video/cccccccc.mp4");
        assert_eq!(
            got,
            format!(
                "<p><a href=\"{PAGE}\" rel=\"noopener noreferrer\">▶ 视频</a></p><p><a href=\"https://other.com/\">▶ 视频</a></p><p><a href=\"files/video/cccccccc.mp4\">▶ x&amp;y.mp4</a></p>"
            )
        );
        let again = attach_video_html(&got, PAGE, Some(0), "a.mp4", "files/video/aaaaaaaa.mp4");
        assert!(again.starts_with("<p><a href=\"files/video/aaaaaaaa.mp4\">▶ a.mp4</a></p>"));
        let appended = attach_video_html(
            "<p>正文</p>",
            PAGE,
            None,
            "a.mp4",
            "files/video/aaaaaaaa.mp4",
        );
        assert_eq!(
            appended,
            "<p>正文</p>\n<p><a href=\"files/video/aaaaaaaa.mp4\">▶ a.mp4</a></p>\n"
        );
    }

    #[test]
    fn html_slot_counts_placeholder_nested_in_outer_anchor() {
        let html = format!(
            "<p><a href=\"https://x.com/w\"><p><a href=\"{PAGE}\">▶ 视频</a></p></a></p><p>中间</p><p><a href=\"{PAGE}\">▶ 视频</a></p>"
        );
        let first = attach_video_html(&html, PAGE, Some(0), "a.mp4", "files/video/aaaaaaaa.mp4");
        assert_eq!(
            first,
            format!(
                "<p><a href=\"https://x.com/w\"><p><a href=\"files/video/aaaaaaaa.mp4\">▶ a.mp4</a></p></a></p><p>中间</p><p><a href=\"{PAGE}\">▶ 视频</a></p>"
            )
        );
        let second = attach_video_html(&html, PAGE, Some(1), "b.mp4", "files/video/bbbbbbbb.mp4");
        assert_eq!(
            second,
            format!(
                "<p><a href=\"https://x.com/w\"><p><a href=\"{PAGE}\">▶ 视频</a></p></a></p><p>中间</p><p><a href=\"files/video/bbbbbbbb.mp4\">▶ b.mp4</a></p>"
            )
        );
    }

    #[test]
    fn html_placeholder_href_entities_are_decoded() {
        let page = "https://example.com/post?a=1&b=2";
        let html = "<p><a href=\"https://example.com/post?a=1&amp;b=2\">▶ 视频</a></p>";
        let got = attach_video_html(html, page, Some(0), "a.mp4", "files/video/aaaaaaaa.mp4");
        assert_eq!(
            got,
            "<p><a href=\"files/video/aaaaaaaa.mp4\">▶ a.mp4</a></p>"
        );
    }

    #[test]
    fn video_name_is_cleaned_and_truncated() {
        assert_eq!(
            sanitize_video_name(" a/b\\\\c[1](2)<x>\n`y`.mp4 "),
            "abc12x y.mp4"
        );
        assert_eq!(sanitize_video_name("  \n "), "视频");
        let long = "长".repeat(500);
        assert_eq!(sanitize_video_name(&long).chars().count(), 200);
    }
}
