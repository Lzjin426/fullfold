//! 行内 Markdown 解析（粗斜体/删除线/代码/链接/图片/自动链接）。

use super::ReleaseNoteSpan;

#[derive(Clone, Copy, Default)]
struct InlineStyle {
    strong: bool,
    italic: bool,
    strike: bool,
    code: bool,
}

const INLINE_TOKEN_PREFIX: &str = "\u{E000}FULLFOLDINLINE";
const INLINE_TOKEN_SUFFIX: &str = "\u{E001}";

fn inline_code_token(index: usize) -> String {
    format!("{INLINE_TOKEN_PREFIX}{index}{INLINE_TOKEN_SUFFIX}")
}

fn inline_token_text<'a>(input: &str, inline_codes: &'a [String]) -> Option<(usize, &'a str)> {
    let rest = input.strip_prefix(INLINE_TOKEN_PREFIX)?;
    let end = rest.find(INLINE_TOKEN_SUFFIX)?;
    let index: usize = rest[..end].parse().ok()?;
    let text = inline_codes.get(index)?;
    Some((
        INLINE_TOKEN_PREFIX.len() + end + INLINE_TOKEN_SUFFIX.len(),
        text,
    ))
}

/// 在任何全局 HTML/注释/实体清理与 autolink 前保护行内代码 span（单/双/多反引号）。
/// 逐行扫描反引号 run：仅与同长度 run 配对；内容逐字转存 token，未闭合/空标记安全降级。
pub(super) fn protect_inline_code(raw: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(raw.len());
    let mut codes = Vec::new();
    for segment in raw.split_inclusive('\n') {
        let (line, newline) = match segment.strip_suffix('\n') {
            Some(line) => (line, "\n"),
            None => (segment, ""),
        };
        protect_inline_code_line(line, &mut out, &mut codes);
        out.push_str(newline);
    }
    (out, codes)
}

fn protect_inline_code_line(line: &str, out: &mut String, codes: &mut Vec<String>) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < line.len() {
        if bytes[i] == b'\\' {
            let esc_start = i;
            while i < bytes.len() && bytes[i] == b'\\' {
                i += 1;
            }
            out.push_str(&line[esc_start..i]);
            if (i - esc_start) % 2 == 1 && i < bytes.len() && bytes[i] == b'`' {
                out.push('`');
                i += 1;
            }
            continue;
        }
        if bytes[i] != b'`' {
            let ch = line[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i] == b'`' {
            i += 1;
        }
        let run_len = i - start;
        let mut search = i;
        let mut close = None;
        while search < bytes.len() {
            if bytes[search] != b'`' {
                search += 1;
                continue;
            }
            let run_start = search;
            while search < bytes.len() && bytes[search] == b'`' {
                search += 1;
            }
            if search - run_start == run_len {
                close = Some((run_start, search));
                break;
            }
        }
        match close {
            Some((close_start, close_end)) => {
                let content = &line[i..close_start];
                if !content.is_empty() {
                    out.push_str(&inline_code_token(codes.len()));
                    codes.push(content.to_string());
                }
                i = close_end;
            }
            None => {
                // 未闭合/空反引号 run：安全降级，跳过标记，不与后文错配。
            }
        }
    }
}

pub(super) fn parse_inlines(raw: &str, inline_codes: &[String]) -> Vec<ReleaseNoteSpan> {
    let normalized: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let normalized = normalized.trim();
    if normalized.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    parse_inline_inner(normalized, InlineStyle::default(), None, inline_codes, &mut out);
    out
}

fn push_span(
    out: &mut Vec<ReleaseNoteSpan>,
    text: &str,
    style: InlineStyle,
    link: Option<&str>,
) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.strong == style.strong
        && last.italic == style.italic
        && last.strike == style.strike
        && last.code == style.code
        && last.link.as_deref() == link
    {
        last.text.push_str(text);
        return;
    }
    out.push(ReleaseNoteSpan {
        text: text.to_string(),
        strong: style.strong,
        italic: style.italic,
        strike: style.strike,
        code: style.code,
        link: link.map(str::to_string),
    });
}

fn flush_plain(
    plain: &mut String,
    out: &mut Vec<ReleaseNoteSpan>,
    style: InlineStyle,
    link: Option<&str>,
) {
    if !plain.is_empty() {
        push_span(out, plain, style, link);
        plain.clear();
    }
}

fn find_link_url_end(after_open: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (index, ch) in after_open.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(index),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// 查找单个强调标记（`*` / `_`）的闭合位置；保留普通乘法与蛇形标识符的字面量。
fn find_single_marker_close(input: &str, start: usize, marker: char) -> Option<usize> {
    let marker_len = marker.len_utf8();
    let after_open = &input[start + marker_len..];
    if after_open.is_empty() || after_open.chars().next().is_some_and(char::is_whitespace) {
        return None;
    }
    if marker == '_'
        && input[..start]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        return None;
    }
    let mut search = start + marker_len;
    while let Some(relative) = input[search..].find(marker) {
        let close = search + relative;
        let before_same = input[..close].chars().next_back() == Some(marker);
        let after_same = input[close + marker_len..].chars().next() == Some(marker);
        if !before_same && !after_same {
            let inner = &input[start + marker_len..close];
            let inner_ok = !inner.is_empty()
                && !inner.chars().next_back().is_some_and(char::is_whitespace);
            let boundary_ok = marker != '_'
                || !input[close + marker_len..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric());
            if inner_ok && boundary_ok {
                return Some(close);
            }
        }
        search = close + marker_len;
    }
    None
}

/// CommonMark intra-word underscore 守卫：前面（跳过连续下划线）是 ASCII 字母数字时，
/// `foo__bar__baz` / `snake_case_name` 这类标识符保持字面量；`__init__` 仍在词首可加粗。
fn underscore_intraword(input: &str, start: usize) -> bool {
    input[..start]
        .chars()
        .rev()
        .skip_while(|c| *c == '_')
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
}

/// 裁剪裸 URL 尾部标点；成对括号保留（如 Wikipedia `Rust_(programming_language)`），
/// 仅裁掉不平衡的多余右括号。
fn trim_bare_url(mut url: &str) -> &str {
    loop {
        let Some(last) = url.chars().next_back() else {
            break;
        };
        let should_trim = match last {
            ')' => {
                let opens = url.chars().filter(|c| *c == '(').count();
                let closes = url.chars().filter(|c| *c == ')').count();
                closes > opens
            }
            '.' | ',' | ';' | ':' | '!' | '?' | ']' | '}' | '>' | '。' | '，' | '；' | '：'
            | '！' | '？' | '）' | '】' | '》' => true,
            _ => false,
        };
        if should_trim {
            url = &url[..url.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    url
}

fn parse_inline_inner(
    input: &str,
    style: InlineStyle,
    link: Option<&str>,
    inline_codes: &[String],
    out: &mut Vec<ReleaseNoteSpan>,
) {
    let mut plain = String::new();
    let mut i = 0;
    while i < input.len() {
        let rest = &input[i..];
        if let Some((token_len, text)) = inline_token_text(rest, inline_codes) {
            flush_plain(&mut plain, out, style, link);
            let mut next = style;
            next.code = true;
            push_span(out, text, next, link);
            i += token_len;
            continue;
        }
        if rest.starts_with('\\') {
            if let Some(next) = rest[1..].chars().next()
                && matches!(
                    next,
                    '\\' | '*' | '_' | '~' | '`' | '[' | ']' | '(' | ')' | '!' | '|' | '#' | '-'
                        | '+' | '.'
                )
            {
                plain.push(next);
                i += 1 + next.len_utf8();
                continue;
            }
        }
        if rest.starts_with('_') && underscore_intraword(input, i) {
            plain.push('_');
            i += 1;
            continue;
        }
        if rest.starts_with("***") || rest.starts_with("___") {
            let marker = &rest[..3];
            if let Some(pos) = rest[3..].find(marker) {
                if pos > 0 {
                    flush_plain(&mut plain, out, style, link);
                    let mut next = style;
                    next.strong = true;
                    next.italic = true;
                    parse_inline_inner(&rest[3..3 + pos], next, link, inline_codes, out);
                    i += 3 + pos + 3;
                    continue;
                }
            }
        }
        if rest.starts_with("**") || rest.starts_with("__") {
            let marker = &rest[..2];
            if let Some(pos) = rest[2..].find(marker) {
                if pos > 0 {
                    flush_plain(&mut plain, out, style, link);
                    let mut next = style;
                    next.strong = true;
                    parse_inline_inner(&rest[2..2 + pos], next, link, inline_codes, out);
                    i += 2 + pos + 2;
                } else {
                    i += 2;
                }
            } else {
                // 未闭合标记作为多余符号清理，不把原始 Markdown 漏给用户。
                i += 2;
            }
            continue;
        }
        if rest.starts_with("~~") {
            if let Some(pos) = rest[2..].find("~~") {
                if pos > 0 {
                    flush_plain(&mut plain, out, style, link);
                    let mut next = style;
                    next.strike = true;
                    parse_inline_inner(&rest[2..2 + pos], next, link, inline_codes, out);
                    i += 2 + pos + 2;
                } else {
                    i += 2;
                }
            } else {
                i += 2;
            }
            continue;
        }
        if rest.starts_with('`') {
            // 有效行内代码已在预处理前转为 token；残余反引号是未闭合/空标记，安全丢弃。
            let run = rest.chars().take_while(|c| *c == '`').count();
            i += run;
            continue;
        }
        if rest.starts_with("![") {
            if let Some(close_label) = rest[2..].find(']') {
                let label_end = 2 + close_label;
                let after_label = &rest[label_end + 1..];
                if let Some(after_open) = after_label.strip_prefix('(')
                    && let Some(close_url) = find_link_url_end(after_open)
                {
                    let alt = rest[2..label_end].trim();
                    let url = after_open[..close_url].trim();
                    flush_plain(&mut plain, out, style, link);
                    if !alt.is_empty() {
                        parse_inline_inner(alt, style, None, inline_codes, out);
                    } else if !url.is_empty() {
                        push_span(out, url, style, None);
                    }
                    i += label_end + 1 + 1 + close_url + 1;
                    continue;
                }
            }
            // 未闭合图片语法：去掉图片前缀 `!`，避免裸漏 `![`。
            i += 1;
            continue;
        }
        if rest.starts_with('[') {
            if let Some(close_label) = rest[1..].find(']') {
                let label_end = 1 + close_label;
                let after_label = &rest[label_end + 1..];
                if let Some(after_open) = after_label.strip_prefix('(')
                    && let Some(close_url) = find_link_url_end(after_open)
                {
                    let label = &rest[1..label_end];
                    let url = after_open[..close_url].trim();
                    flush_plain(&mut plain, out, style, link);
                    let target = if url.is_empty() { None } else { Some(url) };
                    parse_inline_inner(label.trim(), style, target, inline_codes, out);
                    i += label_end + 1 + 1 + close_url + 1;
                    continue;
                }
            }
        }
        if rest.starts_with("http://") || rest.starts_with("https://") {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let url = trim_bare_url(&rest[..end]);
            if !url.is_empty() {
                flush_plain(&mut plain, out, style, link);
                push_span(out, url, style, Some(url));
                i += url.len();
                continue;
            }
        }
        if rest.starts_with('<') {
            if let Some(close) = rest[1..].find('>') {
                let inner = &rest[1..1 + close];
                if inner.starts_with("http://") || inner.starts_with("https://") {
                    flush_plain(&mut plain, out, style, link);
                    push_span(out, inner, style, Some(inner));
                    i += close + 2;
                    continue;
                }
            }
        }
        if (rest.starts_with('*') && !rest.starts_with("**"))
            || (rest.starts_with('_') && !rest.starts_with("__"))
        {
            let marker = rest.chars().next().unwrap();
            if let Some(close) = find_single_marker_close(input, i, marker) {
                let inner = &input[i + marker.len_utf8()..close];
                flush_plain(&mut plain, out, style, link);
                let mut next = style;
                next.italic = true;
                parse_inline_inner(inner, next, link, inline_codes, out);
                i = close + marker.len_utf8();
                continue;
            }
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        plain.push(ch);
        i += ch.len_utf8();
    }
    flush_plain(&mut plain, out, style, link);
}
