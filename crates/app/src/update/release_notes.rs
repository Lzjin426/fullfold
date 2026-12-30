//! 更新发布说明解析：把 GitHub Release Notes 常见 Markdown 转为干净的结构化内容。
//!
//! 只服务于界面展示模型，不依赖 GPUI，便于单测覆盖各种输入与异常符号清理：
//! - 标题 `#` / `##` / `###`（1–6 级归并为 3 级视觉层级）；
//! - 无序项 `-` / `*` / `+`、有序项 `1.` / `1)`，带缩进层级；引用块内的列表/正文拆壳保留；
//! - 行内粗体 `**…**` / `__…__`、斜体 `*…*` / `_…_`、删除线 `~~…~~`、行内代码、链接、
//!   图片 `![alt](url)`（保留 alt 文本）、裸 URL 与尖括号自动链接 `<https://…>`；
//! - GFM 表格转为结构化表头/行（界面渲染为列，纯文本转为键值/行摘要，不漏管道与 `---`）；
//! - 空行分段、围栏代码块、HTML 注释/标签/实体清理（十六进制实体、带括号属性标签均可处理）。

/// 行内文本片段：粗体 / 斜体 / 删除线 / 行内代码 / 链接可组合，渲染层用 `StyledText` 高亮。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ReleaseNoteSpan {
    pub text: String,
    pub strong: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
}

/// 发布说明的结构化块。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleaseNoteBlock {
    Heading {
        level: u8,
        spans: Vec<ReleaseNoteSpan>,
    },
    Paragraph {
        spans: Vec<ReleaseNoteSpan>,
    },
    ListItem {
        ordered: bool,
        /// 有序项的编号文本（如 `1.`）；无序项为空字符串。
        marker: String,
        /// 0 为顶级；每 2 个空格递增一级。
        indent: u8,
        spans: Vec<ReleaseNoteSpan>,
    },
    Code {
        text: String,
    },
    Table {
        headers: Vec<Vec<ReleaseNoteSpan>>,
        rows: Vec<Vec<Vec<ReleaseNoteSpan>>>,
    },
}

impl ReleaseNoteBlock {
    /// 块的纯文本摘要（用于搜索、探针与“不含原始 Markdown”断言）。
    pub fn plain_text(&self) -> String {
        let spans_text = |spans: &[ReleaseNoteSpan]| {
            spans
                .iter()
                .map(|span| span.text.as_str())
                .collect::<String>()
        };
        match self {
            ReleaseNoteBlock::Heading { spans, .. } => spans_text(spans),
            ReleaseNoteBlock::Paragraph { spans } => spans_text(spans),
            ReleaseNoteBlock::ListItem {
                ordered,
                marker,
                spans,
                ..
            } => {
                let prefix = if *ordered { marker.as_str() } else { "•" };
                format!("{prefix} {}", spans_text(spans))
            }
            ReleaseNoteBlock::Code { text } => text.clone(),
            ReleaseNoteBlock::Table { headers, rows } => {
                let header_text: Vec<String> = headers.iter().map(|c| spans_text(c)).collect();
                let lines: Vec<String> = rows
                    .iter()
                    .map(|row| {
                        let mut parts = Vec::new();
                        for (i, cell) in row.iter().enumerate() {
                            let value = spans_text(cell);
                            if value.is_empty() {
                                continue;
                            }
                            let head = header_text.get(i).map(String::as_str).unwrap_or("");
                            if head.is_empty() {
                                parts.push(value);
                            } else {
                                parts.push(format!("{head}：{value}"));
                            }
                        }
                        parts.join("；")
                    })
                    .filter(|line| !line.is_empty())
                    .collect();
                if lines.is_empty() {
                    header_text.join(" / ")
                } else {
                    lines.join("\n")
                }
            }
        }
    }
}

/// 发布说明整体纯文本摘要。
pub fn release_notes_plain_text(blocks: &[ReleaseNoteBlock]) -> String {
    blocks
        .iter()
        .map(ReleaseNoteBlock::plain_text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// 解析发布说明为干净的结构化块；`None` / 空白 / 仅有格式符号时返回空列表。
pub fn parse_release_notes(raw: Option<&str>) -> Vec<ReleaseNoteBlock> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    // 先保护围栏代码块再清理非代码文本：代码内的 HTML 标签、注释、实体、尖括号与缩进逐字保留。
    let (protected, code_blocks) = protect_fenced_code(&normalized);
    let (protected, inline_codes) = inline::protect_inline_code(&protected);
    let source = decode_entities(&strip_html_tags(&strip_html_comments(&protected)));
    let lines: Vec<&str> = source.lines().collect();
    let mut blocks = Vec::new();
    let mut paragraph: Vec<String> = Vec::new();
    let mut paragraph_quote = false;
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim();
        if let Some(text) = code_token_text(trimmed, &code_blocks) {
            flush_paragraph(&mut paragraph, &mut blocks, &inline_codes);
            paragraph_quote = false;
            blocks.push(ReleaseNoteBlock::Code { text: text.to_string() });
            index += 1;
            continue;
        }
        if trimmed.is_empty() {
            flush_paragraph(&mut paragraph, &mut blocks, &inline_codes);
            paragraph_quote = false;
            index += 1;
            continue;
        }
        let (body, quoted) = strip_blockquote_prefix(trimmed);
        if body.is_empty() {
            flush_paragraph(&mut paragraph, &mut blocks, &inline_codes);
            paragraph_quote = false;
            index += 1;
            continue;
        }
        if is_horizontal_rule(body) {
            flush_paragraph(&mut paragraph, &mut blocks, &inline_codes);
            paragraph_quote = false;
            index += 1;
            continue;
        }
        if !quoted
            && let Some((headers, rows, consumed)) = parse_table(&lines, index, &inline_codes)
        {
            flush_paragraph(&mut paragraph, &mut blocks, &inline_codes);
            paragraph_quote = false;
            blocks.push(ReleaseNoteBlock::Table { headers, rows });
            index += consumed;
            continue;
        }
        if let Some((level, content)) = parse_heading(body) {
            flush_paragraph(&mut paragraph, &mut blocks, &inline_codes);
            paragraph_quote = false;
            let spans = parse_inlines(&content, &inline_codes);
            if !spans.is_empty() {
                blocks.push(ReleaseNoteBlock::Heading { level, spans });
            }
            index += 1;
            continue;
        }
        let indent = if quoted { 0 } else { indentation_level(line) };
        if let Some((ordered, marker, content)) = parse_list_item(body) {
            flush_paragraph(&mut paragraph, &mut blocks, &inline_codes);
            paragraph_quote = false;
            let spans = parse_inlines(&content, &inline_codes);
            if !spans.is_empty() {
                blocks.push(ReleaseNoteBlock::ListItem {
                    ordered,
                    marker,
                    indent,
                    spans,
                });
            }
            index += 1;
            continue;
        }
        if quoted != paragraph_quote && !paragraph.is_empty() {
            flush_paragraph(&mut paragraph, &mut blocks, &inline_codes);
        }
        paragraph_quote = quoted;
        paragraph.push(body.to_string());
        index += 1;
    }

    flush_paragraph(&mut paragraph, &mut blocks, &inline_codes);
    blocks
}

fn flush_paragraph(
    paragraph: &mut Vec<String>,
    blocks: &mut Vec<ReleaseNoteBlock>,
    inline_codes: &[String],
) {
    if paragraph.is_empty() {
        return;
    }
    let raw = paragraph.join(" ");
    paragraph.clear();
    let spans = parse_inlines(&raw, inline_codes);
    if !spans.is_empty() {
        blocks.push(ReleaseNoteBlock::Paragraph { spans });
    }
}

fn protected_code_token(index: usize) -> String {
    format!("\u{E000}FULLFOLD_CODE_{index}\u{E001}")
}

fn code_token_text<'a>(trimmed: &str, code_blocks: &'a [String]) -> Option<&'a str> {
    let rest = trimmed
        .strip_prefix("\u{E000}FULLFOLD_CODE_")?
        .strip_suffix("\u{E001}")?;
    let index: usize = rest.parse().ok()?;
    code_blocks.get(index).map(String::as_str)
}

/// 先按围栏拆分代码块并占位保护；仅非代码文本参与后续 HTML/注释/实体清理与自动链接。
fn protect_fenced_code(raw: &str) -> (String, Vec<String>) {
    let lines: Vec<&str> = raw.lines().collect();
    let mut out = String::with_capacity(raw.len());
    let mut code_blocks = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let body = strip_blockquote_prefix(line.trim()).0;
        if let Some(fence) = code_fence_marker(body) {
            index += 1;
            let mut code_lines = Vec::new();
            while index < lines.len() {
                let code_line = lines[index];
                let close_body = strip_blockquote_prefix(code_line.trim()).0;
                if code_line.trim_start().starts_with(fence) || close_body.starts_with(fence) {
                    index += 1;
                    break;
                }
                code_lines.push(code_line);
                index += 1;
            }
            let text = code_lines.join("\n");
            if !text.trim().is_empty() {
                let token = protected_code_token(code_blocks.len());
                out.push_str(&token);
                out.push('\n');
                code_blocks.push(text);
            } else {
                out.push('\n');
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
        index += 1;
    }
    (out, code_blocks)
}

fn strip_blockquote_prefix(trimmed: &str) -> (&str, bool) {
    let mut rest = trimmed;
    let mut quoted = false;
    loop {
        let Some(after) = rest.strip_prefix('>') else {
            break;
        };
        quoted = true;
        rest = after.strip_prefix(' ').unwrap_or(after);
    }
    (rest.trim(), quoted)
}

fn parse_table(
    lines: &[&str],
    start: usize,
    inline_codes: &[String],
) -> Option<(
    Vec<Vec<ReleaseNoteSpan>>,
    Vec<Vec<Vec<ReleaseNoteSpan>>>,
    usize,
)> {
    let header_line = lines[start].trim();
    if !header_line.contains('|') || start + 1 >= lines.len() {
        return None;
    }
    let delimiter_line = lines[start + 1].trim();
    if !delimiter_line.contains('|') || !is_table_delimiter(delimiter_line) {
        return None;
    }
    let header_cells = split_table_row(header_line);
    let delimiter_cells = split_table_row(delimiter_line);
    if header_cells.len() != delimiter_cells.len() || header_cells.is_empty() {
        return None;
    }
    let mut raw_rows: Vec<Vec<String>> = Vec::new();
    let mut index = start + 2;
    while index < lines.len() {
        let line = lines[index].trim();
        if line.is_empty() || !line.contains('|') {
            break;
        }
        if code_fence_marker(line).is_some() || parse_heading(line).is_some() {
            break;
        }
        raw_rows.push(split_table_row(line));
        index += 1;
    }
    let cols = raw_rows
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0)
        .max(header_cells.len());
    let headers: Vec<Vec<ReleaseNoteSpan>> = (0..cols)
        .map(|i| parse_inlines(header_cells.get(i).map(String::as_str).unwrap_or(""), inline_codes))
        .collect();
    let rows: Vec<Vec<Vec<ReleaseNoteSpan>>> = raw_rows
        .iter()
        .map(|cells| {
            (0..cols)
                .map(|i| parse_inlines(cells.get(i).map(String::as_str).unwrap_or(""), inline_codes))
                .collect()
        })
        .collect();
    Some((headers, rows, index - start))
}

fn split_table_row(line: &str) -> Vec<String> {
    let mut trimmed = line.trim();
    if trimmed.starts_with('|') {
        trimmed = &trimmed[1..];
    }
    if trimmed.ends_with('|') && !trimmed.ends_with("\\|") {
        trimmed = &trimmed[..trimmed.len() - 1];
    }
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut chars = trimmed.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'|') {
            chars.next();
            cell.push('|');
        } else if ch == '|' {
            cells.push(cell.trim().to_string());
            cell.clear();
        } else {
            cell.push(ch);
        }
    }
    cells.push(cell.trim().to_string());
    cells
}

fn is_table_delimiter(line: &str) -> bool {
    let cells = split_table_row(line);
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let cell = cell.trim();
            let core = cell.strip_prefix(':').unwrap_or(cell);
            let core = core.strip_suffix(':').unwrap_or(core);
            core.len() >= 3 && core.chars().all(|c| c == '-')
        })
}

fn strip_html_comments(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        match after.find("-->") {
            Some(end) => rest = &after[end + 3..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

fn find_tag_close(chars: &[char], start: usize) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut j = start + 1;
    while j < chars.len() {
        let c = chars[j];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        } else if c == '<' && j > start + 1 {
            return None;
        } else if c == '>' {
            return Some(j);
        }
        j += 1;
    }
    None
}

fn strip_html_tags(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '<'
            && let Some(close) = find_tag_close(&chars, i)
        {
            let inner: String = chars[i + 1..close].iter().collect();
            let trimmed = inner.trim();
            // 尖括号自动链接先于 HTML 标签识别保护，绝不把合法 URL 当标签丢掉。
            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                out.push('<');
                i += 1;
                continue;
            }
            if let Some(name) = html_tag_name(&inner) {
                if matches!(
                    name.as_str(),
                    "br" | "p" | "div" | "li" | "summary" | "details" | "ul" | "ol" | "table"
                        | "tr" | "td" | "th"
                ) {
                    out.push('\n');
                }
                i = close + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// 解析合法 HTML/声明标签名；属性里可包含括号、大于号（引号内）等任意字符。
fn html_tag_name(inner: &str) -> Option<String> {
    let rest = inner.strip_prefix('/').unwrap_or(inner);
    let rest = rest.trim_start();
    if rest.starts_with("!DOCTYPE") || rest.starts_with("!doctype") {
        return Some("doctype".to_string());
    }
    if rest.starts_with('!') || rest.starts_with('?') {
        return None;
    }
    // 要求标签名紧贴 `<`（或 `</`），不能把 `< b >` 之类普通文本误当标签。
    if inner.starts_with(char::is_whitespace) {
        return None;
    }
    let name_len = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == ':')
        .count();
    if name_len == 0 {
        return None;
    }
    let name = &rest[..name_len];
    if !name.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let after = &rest[name_len..];
    if after.is_empty() || after.starts_with(char::is_whitespace) || after.starts_with('/') {
        Some(name.to_ascii_lowercase())
    } else {
        None
    }
}

fn decode_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        if let Some(semi) = after.find(';')
            && semi > 0
            && semi <= 12
            && let Some(text) = decode_entity(&after[..semi])
        {
            out.push_str(&text);
            rest = &after[semi + 1..];
            continue;
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn decode_entity(entity: &str) -> Option<String> {
    let named = match entity {
        "nbsp" => Some(" "),
        "amp" => Some("&"),
        "lt" => Some("<"),
        "gt" => Some(">"),
        "quot" => Some("\""),
        "apos" => Some("'"),
        "mdash" => Some("—"),
        "ndash" => Some("–"),
        "hellip" => Some("…"),
        "rsquo" => Some("’"),
        "lsquo" => Some("‘"),
        "ldquo" => Some("“"),
        "rdquo" => Some("”"),
        _ => None,
    };
    if let Some(text) = named {
        return Some(text.to_string());
    }
    let code = if let Some(hex) = entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X")) {
        u32::from_str_radix(hex, 16).ok()
    } else if let Some(dec) = entity.strip_prefix('#') {
        dec.parse::<u32>().ok()
    } else {
        None
    }?;
    let ch = char::from_u32(code)?;
    if ch == '\0' || (ch.is_control() && ch != '\n' && ch != '\t') {
        return Some("\u{FFFD}".to_string());
    }
    Some(ch.to_string())
}

fn code_fence_marker(trimmed: &str) -> Option<&'static str> {
    if trimmed.starts_with("```") {
        Some("```")
    } else if trimmed.starts_with("~~~") {
        Some("~~~")
    } else {
        None
    }
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() >= 3 && compact.chars().all(|c| matches!(c, '-' | '*' | '_'))
}

fn parse_heading(trimmed: &str) -> Option<(u8, String)> {
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = trimmed[hashes..].trim();
    if rest.is_empty() {
        return None;
    }
    let content = rest.trim_end_matches('#').trim().to_string();
    if content.is_empty() {
        return None;
    }
    Some((hashes.min(3) as u8, content))
}

fn indentation_level(line: &str) -> u8 {
    let mut spaces = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => spaces += 1,
            '\t' => spaces += 4,
            _ => break,
        }
    }
    ((spaces / 2).min(4)) as u8
}

fn parse_list_item(trimmed: &str) -> Option<(bool, String, String)> {
    let first = trimmed.chars().next()?;
    if matches!(first, '-' | '*' | '+') {
        let rest = &trimmed[first.len_utf8()..];
        if rest.is_empty() || !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let content = rest.trim().to_string();
        if content.is_empty() {
            return None;
        }
        return Some((false, String::new(), content));
    }
    let digit_len = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
    if digit_len == 0 || digit_len > 3 {
        return None;
    }
    let rest = &trimmed[digit_len..];
    let mut chars = rest.chars();
    let separator = chars.next()?;
    if !matches!(separator, '.' | ')') {
        return None;
    }
    let after = chars.as_str();
    if !after.is_empty() && !after.starts_with(char::is_whitespace) {
        return None;
    }
    let content = after.trim().to_string();
    if content.is_empty() {
        return None;
    }
    Some((true, format!("{}.", &trimmed[..digit_len]), content))
}

mod inline;
use inline::parse_inlines;
