//! 文章正文：纯文本、HTML 清洗、URL 重写与 Quiet DocxXML 导出。

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use ammonia::Builder;
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use url::Url;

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

/// 微信图床同一张图在封面与正文里会带不同尺寸段和追踪参数
/// （封面 `/0?wx_fmt=jpeg`、正文 `/640?wx_fmt=jpeg&wxfrom=5&wx_lazy=1#imgIndex=0`）。
/// 归一化成「主机 + 去掉末尾纯数字尺寸段的路径主干」，用于兜底匹配同一张图。
fn wechat_image_stem(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    if host != "mmbiz.qpic.cn" && host != "mmbiz.qlogo.cn" {
        return None;
    }
    let mut path = url.path().trim_end_matches('/');
    if let Some((head, tail)) = path.rsplit_once('/') {
        if !tail.is_empty() && tail.bytes().all(|byte| byte.is_ascii_digit()) {
            path = head;
        }
    }
    if path.is_empty() {
        return None;
    }
    Some(format!("{host}{path}"))
}

/// 在下载映射里查图片的本地路径。
///
/// 除原样命中外，还兜底三种等价形式：
/// - 反斜杠路径与 `files/` 相对前缀；
/// - 去掉 fragment / 末尾斜杠后的规范 URL；
/// - 微信图床同一张图的尺寸/追踪参数变体（`/0` 与 `/640?wxfrom=5#imgIndex=0`）。
pub(crate) fn lookup_local_image(
    dest: &str,
    mapping: &HashMap<String, String>,
) -> Option<String> {
    if mapping.is_empty() {
        return None;
    }
    if let Some(local) = mapping.get(dest) {
        return Some(local.clone());
    }
    let normalized = dest.replace('\\', "/");
    if let Some(local) = mapping.get(&normalized) {
        return Some(local.clone());
    }
    if let Some(local) = normalized
        .strip_prefix("files/")
        .and_then(|rel| mapping.get(rel))
    {
        return Some(local.clone());
    }
    let canonical = normalize_url(Some(dest));
    if !canonical.is_empty() {
        if let Some(local) = mapping.get(&canonical) {
            return Some(local.clone());
        }
    }
    let stem = wechat_image_stem(dest)?;
    mapping.iter().find_map(|(remote, local)| {
        (wechat_image_stem(remote).as_deref() == Some(stem.as_str())).then(|| local.clone())
    })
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
    lookup_local_image(dest, mapping)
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
                    let local = lookup_local_image(value, &map)
                        .or_else(|| lookup_local_image(&resolved, &map));
                    if let Some(local) = local {
                        return Some(Cow::Owned(snapshot_relative(&local).to_string()));
                    }
                } else if attribute == "srcset" || attribute == "sizes" {
                    return None;
                }
            }
            Some(Cow::Borrowed(value))
        });
    builder.clean(source_html).to_string()
}


/// 生成 Quiet DocxXML 片段与需要复制的资源文件。
///
/// 产出遵循 Quiet 自己的 `docxml.rs` 读写规则：公式用 `<latex>`、代码块带
/// `<pre lang="…">`、任务列表用 `<checkbox done="…">`、来源用可点击 `<a href>`，
/// 图片一律作块级元素（不嵌在 `<p>` 里），并附带高亮批注。
/// Fullfold 的 4 种划词色 → Quiet DocxXML 行内背景色名。
fn quiet_highlight_color(color: &str) -> &'static str {
    match color.trim().to_ascii_lowercase().as_str() {
        "green" => "light-green",
        "blue" => "light-blue",
        "pink" => "light-red",
        _ => "light-yellow",
    }
}

#[derive(Clone, Copy)]
struct HlSpan {
    index: usize,
    start: usize,
    end: usize,
    color: &'static str,
}

/// 把划词换算成源码字节区间；越界/空区间丢弃，重叠时先出现者优先。
fn quiet_highlight_spans(highlights: &[crate::api::Highlight], len: usize) -> Vec<HlSpan> {
    let mut out: Vec<HlSpan> = Vec::new();
    for (index, hl) in highlights.iter().enumerate() {
        let start = hl.start.min(len);
        let end = hl.end.min(len);
        if start >= end {
            continue;
        }
        out.push(HlSpan {
            index,
            start,
            end,
            color: quiet_highlight_color(&hl.color),
        });
    }
    out.sort_by_key(|s| (s.start, s.end));
    out
}

fn hl_color_at(spans: &[HlSpan], pos: usize) -> Option<(&'static str, usize)> {
    spans
        .iter()
        .find(|s| s.start <= pos && pos < s.end)
        .map(|s| (s.color, s.index))
}

/// 打开/切换/关闭原位高亮 span；颜色不变时什么都不做。
fn set_hl_span(out: &mut String, state: &mut Option<&'static str>, color: Option<&'static str>) {
    if *state == color {
        return;
    }
    if state.take().is_some() {
        out.push_str("</span>");
    }
    if let Some(color) = color {
        out.push_str(&format!("<span background-color=\"{color}\">"));
        *state = Some(color);
    }
}

/// 纯表情/换行等无需高亮的文本：确保 span 关闭。
fn close_hl_span(out: &mut String, state: &mut Option<&'static str>) {
    if state.take().is_some() {
        out.push_str("</span>");
    }
}

/// DocxXML 中一个可被 Quiet `blocks` 识别的正文块（用于批注定位）。
#[derive(Debug, Clone)]
pub struct QuietXmlBlock {
    /// 块内纯文本（不含标签），与 `quiet blocks --json` 的 text 对齐。
    pub text: String,
    /// 块在 Markdown 源码中的起始字节。
    pub start: usize,
    /// 块在 Markdown 源码中的结束字节。
    pub end: usize,
    /// 是否允许挂原生批注（标题/表格/代码块不挂）。
    pub commentable: bool,
    /// 块在 Markdown 源码中的原始切片（用于计算 quote 在块内的第几次出现）。
    pub source_text: String,
}

/// XML 导出结果：正文、资源、块信息与未能原位高亮的划词下标。
pub(crate) struct QuietXmlExport {
    pub xml: String,
    pub assets: Vec<PathBuf>,
    /// 与 `assets` 一一对应的 `.assets/` 文件名（可能因重名加哈希前缀）。
    pub asset_names: Vec<String>,
    pub blocks: Vec<QuietXmlBlock>,
    pub unplaced: Vec<usize>,
}

/// 带「未原位」报告的 XML 导出；旧调用方仍用上面的二元组包装。
#[allow(clippy::too_many_arguments)]
pub(crate) fn quiet_export_report(
    item_dir: &Path,
    title: &str,
    markdown: &str,
    source_url: Option<&str>,
    author: Option<&str>,
    published_at: Option<&str>,
    tags: &[String],
    added_at: Option<&str>,
    note: &str,
    cover: Option<&str>,
    highlights: &[crate::api::Highlight],
    excerpt: Option<&str>,
) -> QuietXmlExport {
    let mut assets: Vec<PathBuf> = Vec::new();
    let mut asset_names: Vec<String> = Vec::new();
    let mut asset_map: HashMap<String, String> = HashMap::new();

    if let Some(cover) = cover {
        let path = item_dir.join(cover);
        if path.is_file() {
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                let key = cover.replace('\\', "/");
                let name = unique_asset_name(&asset_map, name, &key);
                asset_map.insert(key, name.clone());
                assets.push(path);
                asset_names.push(name);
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
                let name = unique_asset_name(&asset_map, name, &relative);
                asset_map.insert(relative, name.clone());
                assets.push(path);
                asset_names.push(name);
            }
        }
    }

    let referenced: HashSet<String> = image_destinations(markdown).into_iter().collect();
    let mut out = String::new();
    out.push_str("<title>");
    out.push_str(&escape_xml(title));
    out.push_str("</title>");
    let mut blocks: Vec<QuietXmlBlock> = Vec::new();
    let mut synthetic = |text: &str| {
        if !text.trim().is_empty() {
            blocks.push(QuietXmlBlock {
                text: text.trim().to_string(),
                start: 0,
                end: 0,
                commentable: false,
                source_text: String::new(),
            });
        }
    };
    // 元信息引用块：作者 / 日期 / 剪藏日期 / 标签 / 原文链接。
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
    let source_url = source_url.map(str::trim).filter(|s| !s.is_empty());
    if !meta_parts.is_empty() || source_url.is_some() {
        out.push_str("<blockquote>");
        if !meta_parts.is_empty() {
            out.push_str("<p>");
            out.push_str(&escape_xml(&meta_parts.join(" · ")));
            out.push_str("</p>");
        }
        if let Some(url) = source_url {
            out.push_str("<p><a href=\"");
            out.push_str(&escape_attr(url));
            out.push_str("\">原文：");
            out.push_str(&escape_xml(url));
            out.push_str("</a></p>");
        }
        out.push_str("</blockquote>");
    }

    // 文章备注：与 Markdown 导出一致，放在正文之前。
    let has_note = !note.trim().is_empty();
    if has_note {
        out.push_str("<h2>备注</h2>");
        for para in note.split('\n') {
            if para.trim().is_empty() {
                continue;
            }
            out.push_str("<p>");
            out.push_str(&escape_xml(para.trim_end()));
            out.push_str("</p>");
        }
    }

    // 与 Quiet blocks 对齐：跳过 <title>，把元信息与备注按 XML 产出顺序登记。
    if !meta_parts.is_empty() {
        synthetic(&meta_parts.join(" · "));
    }
    if let Some(url) = source_url {
        synthetic(&format!("原文：{url}"));
    }
    if has_note {
        synthetic("备注");
        for para in note.split('\n') {
            if !para.trim().is_empty() {
                synthetic(para.trim_end());
            }
        }
    }

    if let Some(cover) = cover {
        if !referenced.contains(cover) {
            if let Some(name) = asset_map.get(&cover.replace('\\', "/")) {
                out.push_str(&format!("<img src=\".assets/{}\"/>", escape_attr(name)));
            }
        }
    }

    // 与标题重复的首个一级标题不进入正文（保留字节长度，划词偏移不漂移）。
    let source = mask_duplicate_title(markdown, title);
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
    let suspend_inline = |out: &mut String, inline: &mut Vec<InlineEl>, hl: &mut Option<&'static str>| {
        close_hl_span(out, hl);
        for el in inline.iter_mut().rev() {
            if matches!(el.state, InlineState::Open) {
                out.push_str(el.close_tag());
                el.state = InlineState::Suspended;
            }
        }
    };
    let hl_spans = quiet_highlight_spans(highlights, markdown.len());
    let mut placed: std::collections::HashSet<usize> = std::collections::HashSet::new();
    let mut hl_state: Option<&'static str> = None;
    let mut in_code_block = false;
    let mut saw_text = false;
    let mut open_blocks: Vec<(BlockKind, String, usize)> = Vec::new();
    let mut options = Options::all();
    options.remove(Options::ENABLE_SMART_PUNCTUATION);
    for (event, range) in Parser::new_ext(&source, options).into_offset_iter() {
        let is_block_html = matches!(event, Event::Html(_));
        match event {
            Event::Start(Tag::Paragraph) => {
                close_hl_span(&mut out, &mut hl_state);
                p_pending = true;
                in_paragraph = true;
                // 列表项里的段落不再单独开块，避免文本重复。
                if !open_blocks.iter().any(|(kind, _, _)| *kind == BlockKind::Item) {
                    open_blocks.push((BlockKind::Paragraph, String::new(), range.start));
                }
            }
            Event::End(TagEnd::Paragraph) => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                in_paragraph = false;
                if p_open {
                    out.push_str("</p>");
                }
                p_pending = false;
                p_open = false;
                inline.clear();
                finish_block(&mut open_blocks, &mut blocks, BlockKind::Paragraph, range.end);
            }
            Event::Start(Tag::Heading { level, .. }) => {
                close_hl_span(&mut out, &mut hl_state);
                let level = effective_heading_level(level, has_note);
                out.push_str(&format!("<{level}>"));
                p_pending = false;
                open_blocks.push((BlockKind::Heading, String::new(), range.start));
            }
            Event::End(TagEnd::Heading(level)) => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                let level = effective_heading_level(level, has_note);
                out.push_str(&format!("</{level}>"));
                inline.clear();
                finish_block(&mut open_blocks, &mut blocks, BlockKind::Heading, range.end);
            }
            Event::Start(Tag::BlockQuote(_)) => {
                close_hl_span(&mut out, &mut hl_state);
                out.push_str("<blockquote>");
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                if p_open {
                    out.push_str("</p>");
                    p_open = false;
                }
                p_pending = false;
                inline.clear();
                out.push_str("</blockquote>");
            }
            Event::Start(Tag::List(ordered)) => {
                close_hl_span(&mut out, &mut hl_state);
                if ordered.is_some() {
                    out.push_str("<ol>");
                } else {
                    out.push_str("<ul>");
                }
            }
            Event::End(TagEnd::List(ordered)) => {
                close_hl_span(&mut out, &mut hl_state);
                if ordered {
                    out.push_str("</ol>");
                } else {
                    out.push_str("</ul>");
                }
            }
            Event::Start(Tag::Item) => {
                out.push_str("<li>");
                task_stack.push(false);
                open_blocks.push((BlockKind::Item, String::new(), range.start));
            }
            Event::End(TagEnd::Item) => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                inline.clear();
                if task_stack.pop().unwrap_or(false) {
                    out.push_str("</checkbox>");
                    task_open = task_open.saturating_sub(1);
                }
                out.push_str("</li>");
                finish_block(&mut open_blocks, &mut blocks, BlockKind::Item, range.end);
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
                close_hl_span(&mut out, &mut hl_state);
                table_body_open = false;
                out.push_str("<table>");
            }
            Event::End(TagEnd::Table) => {
                close_hl_span(&mut out, &mut hl_state);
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
                open_blocks.push((BlockKind::Cell, String::new(), range.start));
            }
            Event::End(TagEnd::TableCell) => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                inline.clear();
                out.push_str(if in_table_head { "</th>" } else { "</td>" });
                finish_block(&mut open_blocks, &mut blocks, BlockKind::Cell, range.end);
            }
            Event::Start(Tag::Strong) => {
                close_hl_span(&mut out, &mut hl_state);
                inline.push(InlineEl::style(InlineStyle::Strong));
            }
            Event::End(TagEnd::Strong) => close_inline(&mut out, &mut inline, &mut hl_state),
            Event::Start(Tag::Emphasis) => {
                close_hl_span(&mut out, &mut hl_state);
                inline.push(InlineEl::style(InlineStyle::Emphasis));
            }
            Event::End(TagEnd::Emphasis) => close_inline(&mut out, &mut inline, &mut hl_state),
            Event::Start(Tag::Strikethrough) => {
                close_hl_span(&mut out, &mut hl_state);
                inline.push(InlineEl::style(InlineStyle::Strikethrough));
            }
            Event::End(TagEnd::Strikethrough) => close_inline(&mut out, &mut inline, &mut hl_state),
            Event::Start(Tag::CodeBlock(kind)) => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                if p_open {
                    out.push_str("</p>");
                    p_open = false;
                }
                p_pending = in_paragraph;
                let lang = match kind {
                    pulldown_cmark::CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '+' && c != '#')
                        .to_string(),
                    pulldown_cmark::CodeBlockKind::Indented => String::new(),
                };
                in_code_block = true;
                open_blocks.push((BlockKind::Code, String::new(), range.start));
                if lang.is_empty() {
                    out.push_str("<pre><code>");
                } else {
                    out.push_str(&format!("<pre lang=\"{}\"><code>", escape_attr(&lang)));
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                close_hl_span(&mut out, &mut hl_state);
                in_code_block = false;
                out.push_str("</code></pre>");
                finish_block(&mut open_blocks, &mut blocks, BlockKind::Code, range.end);
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                // 等真正有行内文字时再吐 `<a>`，避免把块级图片包进链接。
                close_hl_span(&mut out, &mut hl_state);
                inline.push(InlineEl::link(dest_url.to_string()));
            }
            Event::End(TagEnd::Link) => close_inline(&mut out, &mut inline, &mut hl_state),
            Event::Start(Tag::Image { dest_url, .. }) => {
                close_hl_span(&mut out, &mut hl_state);
                in_image = true;
                let src = image_src(&dest_url, &asset_map);
                let img = format!("<img src=\"{}\"/>", escape_attr(&src));
                // 图片一律作块级元素：先逆序关掉已打开的行内标签，再关段落，
                // 绝不产生 `<p><a><strong>…</p><img/></a></strong>` 这种交叉标签。
                suspend_inline(&mut out, &mut inline, &mut hl_state);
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
                append_block_text(&mut open_blocks, &text);
                let intersects = hl_spans
                    .iter()
                    .any(|span| span.start < range.end && range.start < span.end);
                if in_code_block || hl_spans.is_empty() || !intersects {
                    close_hl_span(&mut out, &mut hl_state);
                    out.push_str(&escape_xml(&text));
                    if !text.trim().is_empty() {
                        saw_text = true;
                    }
                } else {
                    let raw = source.get(range.clone()).unwrap_or("");
                    let map = SourceTextMap::new(raw, &text);
                    let mut cur = range.start;
                    while cur < range.end {
                        let hit = hl_color_at(&hl_spans, cur);
                        let color = hit.map(|(color, _)| color);
                        let mut next = range.end;
                        if let Some(span) = hl_spans.iter().find(|s| s.start <= cur && cur < s.end) {
                            next = next.min(span.end);
                        }
                        if let Some(span) = hl_spans.iter().find(|s| s.start > cur) {
                            next = next.min(span.start);
                        }
                        if next <= cur {
                            break;
                        }
                        let a = map.index(cur - range.start);
                        let b = map.index(next - range.start);
                        set_hl_span(&mut out, &mut hl_state, color);
                        if b > a {
                            if let Some((_, index)) = hit {
                                placed.insert(index);
                            }
                            out.push_str(&escape_xml(&text[a..b]));
                            if !text[a..b].trim().is_empty() {
                                saw_text = true;
                            }
                        }
                        cur = next;
                    }
                }
            }
            Event::Code(code) if !in_image => {
                ensure_p(&mut out, &mut p_pending, &mut p_open);
                open_inline(&mut out, &mut inline);
                close_hl_span(&mut out, &mut hl_state);
                append_block_text(&mut open_blocks, &code);
                out.push_str("<code>");
                out.push_str(&escape_xml(&code));
                out.push_str("</code>");
            }
            Event::InlineMath(math) if !in_image => {
                ensure_p(&mut out, &mut p_pending, &mut p_open);
                open_inline(&mut out, &mut inline);
                close_hl_span(&mut out, &mut hl_state);
                out.push_str(&format!(
                    "<latex>{}</latex>",
                    escape_xml(&math.replace("\r\n", "\n"))
                ));
            }
            Event::DisplayMath(math) if !in_image => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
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
            Event::SoftBreak if !in_image => {
                append_block_text(&mut open_blocks, " ");
                out.push(' ');
            }
            Event::HardBreak if !in_image => {
                close_hl_span(&mut out, &mut hl_state);
                ensure_p(&mut out, &mut p_pending, &mut p_open);
                open_inline(&mut out, &mut inline);
                append_block_text(&mut open_blocks, " ");
                out.push_str("<br/>");
            }
            Event::Rule => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                if p_open {
                    out.push_str("</p>");
                    p_open = false;
                }
                p_pending = false;
                out.push_str("<hr/>");
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                let plain = quiet_md::prepare_html_fragment(&html);
                let plain = plain.trim();
                if plain.is_empty() {
                    continue;
                }
                if is_block_html {
                    close_hl_span(&mut out, &mut hl_state);
                    suspend_inline(&mut out, &mut inline, &mut hl_state);
                    if p_open {
                        out.push_str("</p>");
                        p_open = false;
                    }
                    p_pending = in_paragraph;
                    for line in plain.lines().filter(|line| !line.trim().is_empty()) {
                        out.push_str("<p>");
                        out.push_str(&escape_xml(line.trim()));
                        out.push_str("</p>");
                        saw_text = true;
                    }
                } else {
                    ensure_p(&mut out, &mut p_pending, &mut p_open);
                    open_inline(&mut out, &mut inline);
                    close_hl_span(&mut out, &mut hl_state);
                    append_block_text(&mut open_blocks, plain);
                    out.push_str(&escape_xml(plain));
                    saw_text = true;
                }
            }
            _ => {}
        }
    }
    let _ = task_open;
    close_hl_span(&mut out, &mut hl_state);
    suspend_inline(&mut out, &mut inline, &mut hl_state);
    if p_open {
        out.push_str("</p>");
    }
    while let Some((kind, text, start)) = open_blocks.pop() {
        finalize_block(kind, text, start, source.len(), &mut blocks);
    }
    for block in &mut blocks {
        block.source_text = source
            .get(block.start..block.end)
            .unwrap_or("")
            .to_string();
    }

    if !saw_text {
        out.push_str("<p>（网页正文未提取到文字内容，已保留封面与来源）</p>");
        if let Some(ex) = excerpt.map(str::trim).filter(|s| !s.is_empty()) {
            out.push_str("<blockquote><p>摘要：");
            out.push_str(&escape_xml(&one_line(ex)));
            out.push_str("</p></blockquote>");
        }
    }

    let unplaced = highlights
        .iter()
        .enumerate()
        .filter(|(index, hl)| {
            hl.start < hl.end
                && hl.start < markdown.len()
                && !placed.contains(index)
        })
        .map(|(index, _)| index)
        .collect();
    QuietXmlExport {
        xml: out,
        assets,
        asset_names,
        blocks,
        unplaced,
    }
}

fn effective_heading_level(level: HeadingLevel, has_note: bool) -> HeadingLevel {
    if has_note && level == HeadingLevel::H1 {
        HeadingLevel::H2
    } else {
        level
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Paragraph,
    Heading,
    Item,
    Cell,
    Code,
}

fn append_block_text(open: &mut [(BlockKind, String, usize)], text: &str) {
    if let Some((_, buffer, _)) = open.last_mut() {
        buffer.push_str(text);
    }
}

fn finish_block(
    open: &mut Vec<(BlockKind, String, usize)>,
    blocks: &mut Vec<QuietXmlBlock>,
    kind: BlockKind,
    end: usize,
) {
    if let Some(pos) = open.iter().rposition(|(k, _, _)| *k == kind) {
        while open.len() > pos {
            let (kind, text, start) = open.pop().expect("block exists");
            finalize_block(kind, text, start, end, blocks);
        }
    }
}

fn finalize_block(
    kind: BlockKind,
    text: String,
    start: usize,
    end: usize,
    blocks: &mut Vec<QuietXmlBlock>,
) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    blocks.push(QuietXmlBlock {
        text: text.to_string(),
        start,
        end,
        commentable: matches!(kind, BlockKind::Paragraph | BlockKind::Item),
        source_text: String::new(),
    });
}

/// 把与文档标题重复的首个一级标题行替换成等长空格，保留源码偏移。
fn mask_duplicate_title(markdown: &str, title: &str) -> String {
    let want = one_line(title);
    let mut out = String::with_capacity(markdown.len());
    let mut fence: Option<(char, usize)> = None;
    let mut masked = false;
    for line in markdown.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        if let Some((ch, len)) = fence {
            out.push_str(line);
            if is_closing_fence(body, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(body) {
            fence = Some(opened);
            out.push_str(line);
            continue;
        }
        if !masked {
            if let Some((1, text)) = quiet_md::heading_level(body) {
                if one_line(&text) != want {
                    out.push_str(line);
                    continue;
                }
                out.push_str(&" ".repeat(body.len()));
                if line.ends_with('\n') {
                    out.push('\n');
                }
                masked = true;
                continue;
            }
        }
        out.push_str(line);
    }
    out
}

/// 源码切片到渲染文本下标的映射：处理反斜杠转义与 HTML 实体，绝不切碎 UTF-8。
struct SourceTextMap<'a> {
    raw_len: usize,
    text: &'a str,
    boundaries: Vec<(usize, usize)>,
}

impl<'a> SourceTextMap<'a> {
    fn new(raw: &str, text: &'a str) -> Self {
        // 绝大多数 Text 事件源码与渲染文本完全一致，直接一一对应。
        if raw == text {
            return Self {
                raw_len: raw.len(),
                text,
                boundaries: (0..=raw.len()).map(|i| (i, i)).collect(),
            };
        }
        let mut boundaries = vec![(0usize, 0usize)];
        let mut ri = 0usize;
        let mut ti = 0usize;
        while ri < raw.len() {
            let ch = raw[ri..].chars().next().unwrap_or(' ');
            if ch == '\\' {
                // Markdown 只把反斜杠当作 ASCII 标点的转义；`C:\\Users` 的反斜杠原样保留。
                let escaped = raw[ri + 1..].chars().next().filter(|c| c.is_ascii_punctuation());
                if let Some(next) = escaped {
                    ri += 1 + next.len_utf8();
                    ti = (ti + next.len_utf8()).min(text.len());
                } else {
                    ri += ch.len_utf8();
                    ti = (ti + ch.len_utf8()).min(text.len());
                }
            } else if ch == '&' {
                if let Some((decoded, used)) = quiet_md::decode_entity_at(&raw[ri..]) {
                    ri += used;
                    ti = (ti + decoded.len_utf8()).min(text.len());
                } else {
                    ri += ch.len_utf8();
                    ti = (ti + ch.len_utf8()).min(text.len());
                }
            } else {
                ri += ch.len_utf8();
                ti = (ti + ch.len_utf8()).min(text.len());
            }
            boundaries.push((ri, ti));
        }
        Self {
            raw_len: raw.len(),
            text,
            boundaries,
        }
    }

    fn index(&self, off: usize) -> usize {
        if off >= self.raw_len {
            return self.text.len();
        }
        let mut out = self
            .boundaries
            .iter()
            .rev()
            .find(|(raw, _)| *raw <= off)
            .map(|(_, text)| *text)
            .unwrap_or(0)
            .min(self.text.len());
        while out > 0 && !self.text.is_char_boundary(out) {
            out -= 1;
        }
        out
    }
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
fn close_inline(out: &mut String, inline: &mut Vec<InlineEl>, hl: &mut Option<&'static str>) {
    close_hl_span(out, hl);
    match inline.pop() {
        Some(el) if matches!(el.state, InlineState::Open) => out.push_str(el.close_tag()),
        // Suspended：图片后面没有文字，标签已经关过，不再重开也不再补闭标签。
        _ => {}
    }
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

/// 按 Quiet 导入规则中和批注文本里的 wiki 链接与块级标记。
pub fn quiet_sanitize_annotation(text: &str) -> String {
    quiet_md::sanitize_quiet_annotation(text)
}

/// 防止批注首行被 Quiet 误认成 callout。
pub fn quiet_defuse_callout(line: &str) -> String {
    quiet_md::defuse_callout(line)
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

/// 同一篇里封面与内联图重名时，给后出现的资产加短哈希前缀，避免互相覆盖。
fn unique_asset_name(map: &HashMap<String, String>, desired: &str, key: &str) -> String {
    if !map.values().any(|name| name == desired) {
        return desired.to_string();
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(key, &mut hasher);
    format!("{:08x}-{desired}", std::hash::Hasher::finish(&hasher) as u32)
}

fn escape_attr(value: &str) -> String {
    escape_xml(value)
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
fn video_link_line(name: &str, rel: &str) -> String {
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


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_text_map_keeps_windows_backslashes_and_fast_path() {
        let win = format!("C:{}Users", '\\');
        let raw = format!("{win}{}alice{}notes", '\\', '\\');
        let map = SourceTextMap::new(&raw, &raw);
        assert_eq!(map.index(win.len()), win.len());
        assert_eq!(map.index(raw.len()), raw.len());

        let raw = format!("{win}{}a {}& b", '\\', '\\');
        let text = format!("{win}{}a & b", '\\');
        let map = SourceTextMap::new(&raw, &text);
        let slash = raw.find("\\&").unwrap();
        assert_eq!(map.index(slash), text.find('&').unwrap());
        assert_eq!(map.index(raw.len()), text.len());
    }

    #[test]
    fn duplicate_asset_basenames_get_distinct_xml_names() {
        let mut map = HashMap::new();
        let cover = unique_asset_name(&map, "cover.png", "files/cover.png");
        map.insert("files/cover.png".into(), cover.clone());
        let inline = unique_asset_name(&map, "cover.png", "files/inline/cover.png");
        assert_eq!(cover, "cover.png");
        assert_ne!(inline, cover);
        assert!(inline.ends_with("-cover.png"), "{inline}");
    }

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
    fn maps_wechat_cover_and_body_image_variants_to_one_local_file() {
        let mut mapping = HashMap::new();
        mapping.insert(
            "https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png&wxfrom=5&wx_lazy=1".to_string(),
            "files/inline/aaaa1111.png".to_string(),
        );
        let md = concat!(
            "![封面](https://mmbiz.qpic.cn/mmbiz_png/abc/0?wx_fmt=png)\n\n",
            "![正文](https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png&wxfrom=5&wx_lazy=1#imgIndex=0)\n\n",
            "![别的图](https://mmbiz.qpic.cn/mmbiz_png/other/640?wx_fmt=png)\n"
        );
        let got = rewrite_markdown_urls(md, &mapping);
        assert!(got.contains("![封面](files/inline/aaaa1111.png)"), "{got}");
        assert!(got.contains("![正文](files/inline/aaaa1111.png)"), "{got}");
        // 不同 token 不能被路径主干兜底误映射。
        assert!(got.contains("![别的图](https://mmbiz.qpic.cn/mmbiz_png/other/640?wx_fmt=png)"), "{got}");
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
        let md = "[![Logo](</Users/alice/my lib/a.png> \"标题\")](https://example.com/path_(1)) [![B](/tmp/b.jpg 't')](https://b.com)";
        let got = normalize_markdown_images_for_quiet(md);
        assert_eq!(got, "![Logo](/Users/alice/my lib/a.png)\n\n![B](/tmp/b.jpg)");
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
        let md = "![图1](/Users/alice/My Library/pic (1).jpg) ![图2](/Users/alice/My Library/pic (2).png \"caption\")";
        let got = normalize_markdown_images_for_quiet(md);
        assert_eq!(
            got,
            "![图1](/Users/alice/My Library/pic (1).jpg)\n\n![图2](/Users/alice/My Library/pic (2).png)"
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
