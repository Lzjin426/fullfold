//! 文章正文：纯文本、HTML 清洗、URL 重写与 Quiet DocxXML 导出。

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use ammonia::Builder;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use url::Url;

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
            Event::SoftBreak => out.push(' '),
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

/// 把 Markdown 里的远程图片/链接地址替换成本地相对路径。
pub(crate) fn rewrite_markdown_urls(markdown: &str, mapping: &HashMap<String, String>) -> String {
    let mut keys: Vec<&String> = mapping.keys().filter(|key| !key.is_empty()).collect();
    keys.sort_by_key(|key| std::cmp::Reverse(key.len()));
    let mut out = markdown.to_string();
    for remote in keys {
        let local = &mapping[remote];
        out = out.replace(&format!("](<{remote}>)"), &format!("](<{local}>)"));
        out = out.replace(&format!("]({remote}"), &format!("]({local}"));
        out = out.replace(&format!("<{remote}>"), &format!("<{local}>"));
        out = out.replace(&format!("src=\"{remote}\""), &format!("src=\"{local}\""));
        out = out.replace(&format!("src='{remote}'"), &format!("src='{local}'"));
    }
    out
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
                        return Some(Cow::Owned(local.clone()));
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
pub(crate) fn quiet_export(
    item_dir: &Path,
    title: &str,
    markdown: &str,
    source_url: Option<&str>,
    cover: Option<&str>,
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
    for event in Parser::new_ext(markdown, Options::all()) {
        match event {
            Event::Start(Tag::Paragraph) => out.push_str("<p>"),
            Event::End(TagEnd::Paragraph) => out.push_str("</p>"),
            Event::Start(Tag::Heading { level, .. }) => {
                out.push_str(&format!("<{level}>"));
            }
            Event::End(TagEnd::Heading(level)) => {
                out.push_str(&format!("</{level}>"));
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
            Event::Start(Tag::Item) => out.push_str("<li>"),
            Event::End(TagEnd::Item) => out.push_str("</li>"),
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
                out.push_str(if in_table_head { "</th>" } else { "</td>" });
            }
            Event::Start(Tag::Strong) => out.push_str("<strong>"),
            Event::End(TagEnd::Strong) => out.push_str("</strong>"),
            Event::Start(Tag::Emphasis) => out.push_str("<em>"),
            Event::End(TagEnd::Emphasis) => out.push_str("</em>"),
            Event::Start(Tag::Strikethrough) => out.push_str("<s>"),
            Event::End(TagEnd::Strikethrough) => out.push_str("</s>"),
            Event::Start(Tag::CodeBlock(_)) => out.push_str("<pre><code>"),
            Event::End(TagEnd::CodeBlock) => out.push_str("</code></pre>"),
            Event::Start(Tag::Link { dest_url, .. }) => {
                out.push_str(&format!("<a href=\"{}\">", escape_xml(&dest_url)));
            }
            Event::End(TagEnd::Link) => out.push_str("</a>"),
            Event::Start(Tag::Image { dest_url, .. }) => {
                in_image = true;
                let src = image_src(&dest_url, &asset_map);
                out.push_str(&format!("<img src=\"{}\"/>", escape_xml(&src)));
            }
            Event::End(TagEnd::Image) => in_image = false,
            Event::Text(text) if !in_image => out.push_str(&escape_xml(&text)),
            Event::Code(code) if !in_image => {
                out.push_str("<code>");
                out.push_str(&escape_xml(&code));
                out.push_str("</code>");
            }
            Event::InlineMath(math) | Event::DisplayMath(math) if !in_image => {
                out.push_str(&escape_xml(&math));
            }
            Event::SoftBreak => out.push(' '),
            Event::HardBreak => out.push_str("<br/>"),
            Event::Rule => out.push_str("<hr/>"),
            Event::Html(_) | Event::InlineHtml(_) => {}
            _ => {}
        }
    }

    if let Some(url) = source_url.map(str::trim).filter(|url| !url.is_empty()) {
        out.push_str("<p><cite>");
        out.push_str(&escape_xml(url));
        out.push_str("</cite></p>");
    }

    (out, assets)
}

/// 生成面向 `quiet import` 的 Markdown 文本与同级图片资源列表。
#[allow(clippy::too_many_arguments)]
pub(crate) fn quiet_markdown_article(
    item_dir: &Path,
    title: &str,
    markdown: &str,
    source_url: Option<&str>,
    author: Option<&str>,
    published_at: Option<&str>,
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

    // 元信息引用块（来源链接 / 作者 / 日期）
    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(author) = author.map(str::trim).filter(|s| !s.is_empty()) {
        meta_parts.push(format!("作者：{author}"));
    }
    if let Some(date) = published_at.map(str::trim).filter(|s| !s.is_empty()) {
        meta_parts.push(format!("日期：{date}"));
    }
    if let Some(url) = source_url.map(str::trim).filter(|s| !s.is_empty()) {
        meta_parts.push(format!("原文：[{url}]({url})"));
    }
    if !meta_parts.is_empty() {
        out.push_str("> ");
        out.push_str(&meta_parts.join(" · "));
        out.push_str("\n\n");
    }

    if !note.trim().is_empty() {
        out.push_str("## 备注\n\n");
        out.push_str(note.trim());
        out.push_str("\n\n");
    }

    if include_highlights && !highlights.is_empty() {
        out.push_str("## 划词高亮与批注\n\n");
        for hl in highlights {
            let quote = hl.quote.trim().replace('\n', "\n> ");
            if !quote.is_empty() {
                out.push_str(&format!("> {quote}\n"));
            }
            if !hl.note.trim().is_empty() {
                out.push_str(&format!("\n批注：{}\n", hl.note.trim()));
            }
            out.push('\n');
        }
        out.push_str("---\n\n");
    }

    if let Some(cover) = cover {
        if !referenced.contains(cover) {
            if let Some(local) = mapping.get(&cover.replace('\\', "/")) {
                out.push_str(&format!("![{title}]({local})\n\n"));
            }
        }
    }

    let rewritten = rewrite_markdown_urls(markdown, &mapping);
    out.push_str(rewritten.trim());
    out.push('\n');
    (out, assets)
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
        out.push_str(&format!("> 来源：[{url}]({url})\n\n"));
    }
    if original.is_file() {
        let abs = original.to_string_lossy().replace('\\', "/");
        out.push_str(&format!("![{title}]({abs})\n\n"));
        assets.push(original.to_path_buf());
    }
    if !note.trim().is_empty() {
        out.push_str(note.trim());
        out.push('\n');
    }
    (out, assets)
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
