//! 面向 Quiet.md 的 Markdown 清洗：把网页正文整理成 Quiet 能完整读懂的 Markdown。
//!
//! 规则全部对照真实 Quiet 源码（`quiet-md-pr/crates/core/src/paste.rs`）与其 DocxXML
//! 读写实现（`docxml.rs`）核对后写成：
//!
//! - `[[页面]]` 会被 Quiet 当内部 wiki 链接查库，查不到就 `not_found` 中止整篇导入；
//! - 块级公式的闭合 `$$` 与内容同行时，Quiet 会丢掉那一行内容；
//! - 公式内 `\\` 紧跟字母命令时，Quiet 会吃掉一个反斜杠（换行消失）；
//! - 行内 `$…$` 两侧必须是空白/标点，紧邻汉字时不会识别为公式；
//! - 表格单元格里的 `|` / `｜`（含反引号代码内）会把单元格劈开；
//! - 4 空格缩进代码块、`<details>`、命名实体、`<https://…>`、引用式链接都不会被 Quiet 识别。
//!
//! 所有改写都避开围栏代码块、行内代码与链接目标，绝不改动代码内容。

use std::ops::Range;

/// Quiet 的 `math_boundary`：公式定界符两侧允许的字符。
fn math_boundary(c: Option<char>) -> bool {
    c.is_none_or(|c| {
        c.is_whitespace()
            || c.is_ascii_punctuation()
            || "，。；：！？、（）【】《》“”‘’".contains(c)
    })
}

/// 把整篇 Markdown 清洗成 Quiet 可完整导入的形态。
pub(crate) fn prepare_quiet_markdown(markdown: &str) -> String {
    let text = normalize_newlines(markdown);
    let text = expand_reference_links(&text);
    let text = convert_details(&text);
    let text = strip_html_tags(&text);
    let text = convert_autolinks(&text);
    let text = decode_entities(&text);
    let text = encode_link_dests(&text);
    let text = normalize_dividers(&text);
    let text = defuse_triple_backtick_lines(&text);
    let text = fences_for_indented_code(&text);
    let text = protect_table_pipes(&text);
    let text = normalize_math(&text);
    let text = neutralize_wiki_links(&text);
    collapse_blank_lines(&text)
}

/// 统一换行并去掉行尾多余空格。
pub(crate) fn normalize_newlines(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.split('\n')
        .map(|line| line.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------- 分段：代码 / 链接目标

/// 行内代码 span 的字节区间（含反引号）。与 Quiet 的 `find_run` 规则一致：
/// 只有长度相同的反引号串才闭合。
pub(crate) fn code_ranges(line: &str) -> Vec<Range<usize>> {
    let bytes = line.as_bytes();
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'`' {
            i += 1;
            continue;
        }
        let mut n = 0usize;
        while i + n < bytes.len() && bytes[i + n] == b'`' {
            n += 1;
        }
        let mut j = i + n;
        let mut close = None;
        while j < bytes.len() {
            if bytes[j] == b'`' {
                let mut m = 0usize;
                while j + m < bytes.len() && bytes[j + m] == b'`' {
                    m += 1;
                }
                if m == n {
                    close = Some(j + m);
                    break;
                }
                j += m;
            } else {
                j += 1;
            }
        }
        match close {
            Some(end) => {
                out.push(i..end);
                i = end;
            }
            None => i += n,
        }
    }
    out
}

/// Markdown 链接/图片目标 `](…)` 的区间（含定界符）：里面是 URL，不能改写。
fn destination_ranges(line: &str) -> Vec<Range<usize>> {
    let bytes = line.as_bytes();
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if !(bytes[i] == b']' && bytes[i + 1] == b'(') {
            i += 1;
            continue;
        }
        let open = i + 1;
        let mut depth = 1usize;
        let mut angle = false;
        let mut j = open + 1;
        let mut end = None;
        while j < bytes.len() {
            let b = bytes[j];
            if b == b'\\' {
                j += 2;
                continue;
            }
            if angle {
                if b == b'>' {
                    angle = false;
                    // `<…>` 之后可能还有标题与右括号。
                }
                j += 1;
                continue;
            }
            match b {
                b'<' if bytes[open + 1..j].iter().all(u8::is_ascii_whitespace) => angle = true,
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(j + 1);
                        break;
                    }
                }
                _ => {}
            }
            j += 1;
        }
        match end {
            Some(end) => {
                out.push(open..end);
                i = end;
            }
            None => i += 1,
        }
    }
    out
}

fn protected_ranges(line: &str) -> Vec<Range<usize>> {
    let mut out = code_ranges(line);
    out.extend(destination_ranges(line));
    out.sort_by_key(|r| r.start);
    out
}

fn in_ranges(ranges: &[Range<usize>], at: usize) -> bool {
    ranges.iter().any(|r| r.contains(&at))
}

/// 只改行内代码以外的文字。
fn map_outside_code(line: &str, f: &mut impl FnMut(&str) -> String) -> String {
    let ranges = code_ranges(line);
    let mut out = String::with_capacity(line.len());
    let mut cursor = 0usize;
    for range in &ranges {
        out.push_str(&f(&line[cursor..range.start]));
        out.push_str(&line[range.clone()]);
        cursor = range.end;
    }
    out.push_str(&f(&line[cursor..]));
    out
}

// ---------------------------------------------------------------- 围栏

fn fence_open(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start();
    let ch = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = t.chars().take_while(|&c| c == ch).count();
    if len < 3 {
        return None;
    }
    if ch == '`' && t[len..].contains('`') {
        return None;
    }
    Some((ch, len))
}

fn fence_close(line: &str, ch: char, len: usize) -> bool {
    let t = line.trim_start();
    let n = t.chars().take_while(|&c| c == ch).count();
    n >= len && t[n..].trim().is_empty()
}

// ---------------------------------------------------------------- 引用式链接

/// 收集 `[ref]: url "title"` 定义行，并把 `[text][ref]` 展开成行内链接。
///
/// 只有**真正被引用**的定义行才会被删掉；缩进 4 空格（代码）与中文注释式
/// `[注]: 说明文字` 都不算定义，原样保留。
fn expand_reference_links(doc: &str) -> String {
    let lines: Vec<&str> = doc.split('\n').collect();
    let mut candidates: Vec<(usize, String, String)> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for (idx, line) in lines.iter().enumerate() {
        if let Some((ch, len)) = fence {
            if fence_close(line, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            continue;
        }
        if let Some((label, url)) = reference_definition(line) {
            if !candidates.iter().any(|(_, l, _)| l == &label) {
                candidates.push((idx, label, url));
            }
        }
    }
    if candidates.is_empty() {
        return doc.to_string();
    }
    let mut defs: Vec<(String, String)> = Vec::new();
    let mut drop_lines = vec![false; lines.len()];
    for (idx, label, url) in &candidates {
        let referenced = lines
            .iter()
            .enumerate()
            .any(|(i, line)| i != *idx && mentions_reference(line, label));
        if referenced {
            defs.push((label.clone(), url.clone()));
            drop_lines[*idx] = true;
        }
    }
    if defs.is_empty() {
        return doc.to_string();
    }
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    fence = None;
    for (idx, line) in lines.iter().enumerate() {
        if drop_lines[idx] {
            continue;
        }
        if let Some((ch, len)) = fence {
            out.push((*line).to_string());
            if fence_close(line, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            out.push((*line).to_string());
            continue;
        }
        out.push(resolve_reference_links(line, &defs));
    }
    out.join("\n")
}

/// 该行是否引用了 `[text][label]` / `[label][]`（忽略行内代码）。
fn mentions_reference(line: &str, label: &str) -> bool {
    let wanted = label.to_lowercase();
    let mut found = false;
    map_outside_code(line, &mut |text| {
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() && !found {
            if bytes[i] == b'[' {
                if let Some((label_text, _, after)) = split_label(&text[i..]) {
                    if let Some((ref_label, _, _)) = split_label(after) {
                        let key = if ref_label.trim().is_empty() {
                            label_text.trim().to_lowercase()
                        } else {
                            ref_label.trim().to_lowercase()
                        };
                        if key == wanted {
                            found = true;
                        }
                    }
                }
            }
            let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
            i += ch_len;
        }
        String::new()
    });
    found
}

fn reference_definition(line: &str) -> Option<(String, String)> {
    // 缩进 4 空格是代码块，不是定义行。
    if indent_width(line) >= 4 {
        return None;
    }
    let t = line.trim();
    let rest = t.strip_prefix('[')?;
    let close = rest.find(']')?;
    let label = &rest[..close];
    if label.is_empty() || label.contains(['[', ']', '\n']) {
        return None;
    }
    let after = rest[close + 1..].strip_prefix(':')?;
    let body = after.trim();
    if body.is_empty() {
        return None;
    }
    let (url, tail) = if let Some(inner) = body.strip_prefix('<') {
        let (url, rest) = inner.split_once('>')?;
        (url.to_string(), rest.trim())
    } else {
        let mut parts = body.splitn(2, char::is_whitespace);
        let url = parts.next()?.to_string();
        let tail = parts.next().unwrap_or("").trim();
        (url, tail)
    };
    if !looks_like_reference_target(&url) {
        return None;
    }
    // 目标后面只允许引号/括号标题，散文尾随说明不是定义。
    let len = tail.chars().count();
    let tail_ok = tail.is_empty()
        || (len >= 2
            && ((tail.starts_with('"') && tail.ends_with('"'))
                || (tail.starts_with('\'') && tail.ends_with('\''))
                || (tail.starts_with('(') && tail.ends_with(')'))));
    if !tail_ok {
        return None;
    }
    Some((label.to_lowercase(), url))
}

/// 定义行的目标必须真的像 URL/路径（`[注]: 说明文字` 不算）。
fn looks_like_reference_target(url: &str) -> bool {
    let u = url.trim();
    if u.is_empty() {
        return false;
    }
    let lower = u.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("ftp://")
        || lower.starts_with("file:")
        || lower.starts_with("www.")
        || lower.starts_with('/')
        || lower.starts_with('#')
    {
        return true;
    }
    (u.contains('.') || u.contains('/')) && !u.chars().any(char::is_whitespace)
}

fn resolve_reference_links(line: &str, defs: &[(String, String)]) -> String {
    map_outside_code(line, &mut |text| {
        replace_reference_spans(text, defs)
    })
}

fn replace_reference_spans(text: &str, defs: &[(String, String)]) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            out.push('\\');
            i += 1;
            continue;
        }
        if bytes[i] == b'[' {
            // [text][label] 与 [label][]
            let rest = &text[i..];
            if let Some((label_text, used, after)) = split_label(rest) {
                if let Some((ref_label, ref_used, _)) = split_label(after) {
                    let key = if ref_label.trim().is_empty() {
                        label_text.trim().to_lowercase()
                    } else {
                        ref_label.trim().to_lowercase()
                    };
                    if let Some((_, url)) = defs.iter().find(|(l, _)| l == &key) {
                        let shown = &rest[1..1 + label_text.len()];
                        out.push('[');
                        out.push_str(shown);
                        out.push_str("](");
                        out.push_str(url);
                        out.push(')');
                        i += used + ref_used;
                        continue;
                    }
                }
            }
        }
        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        out.push_str(&text[i..i + ch_len]);
        i += ch_len;
    }
    out
}

/// `[label]` 开头的 label、占用字节数与剩余文本。
fn split_label(s: &str) -> Option<(&str, usize, &str)> {
    let rest = s.strip_prefix('[')?;
    let close = rest.find(']')?;
    let label = &rest[..close];
    if label.contains(['[', ']']) {
        return None;
    }
    Some((label, close + 2, &rest[close + 1..]))
}

// ---------------------------------------------------------------- HTML 残留

/// `<details><summary>x</summary>正文</details>` → `**x**` + 正文。
fn convert_details(doc: &str) -> String {
    let lines: Vec<&str> = doc.split('\n').collect();
    let mut out: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        if let Some((ch, len)) = fence {
            out.push(line.to_string());
            if fence_close(line, ch, len) {
                fence = None;
            }
            i += 1;
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            out.push(line.to_string());
            i += 1;
            continue;
        }
        if !has_details_tag(line) {
            out.push(line.to_string());
            i += 1;
            continue;
        }
        let mut chunk = vec![line.to_string()];
        let mut j = i;
        let mut closed = closes_details(line);
        while !closed {
            j += 1;
            match lines.get(j) {
                Some(next) => {
                    chunk.push((*next).to_string());
                    closed = closes_details(next);
                }
                None => break,
            }
        }
        if !closed {
            // 没有闭合标签：只处理这一行，绝不吞掉后面的全文。
            out.extend(details_to_markdown(line));
            i += 1;
            continue;
        }
        out.extend(details_to_markdown(&chunk.join("\n")));
        i = j + 1;
    }
    out.join("\n")
}

/// 行内代码里的 `<details>` 只是示例，不是 HTML 块。
fn has_details_tag(line: &str) -> bool {
    let ranges = code_ranges(line);
    let lower = line.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(pos) = lower[from..].find("<details") {
        let at = from + pos;
        if !in_ranges(&ranges, at) {
            return true;
        }
        from = at + 1;
    }
    false
}

fn closes_details(line: &str) -> bool {
    let ranges = code_ranges(line);
    let lower = line.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(pos) = lower[from..].find("</details>") {
        let at = from + pos;
        if !in_ranges(&ranges, at) {
            return true;
        }
        from = at + 1;
    }
    false
}

fn details_to_markdown(chunk: &str) -> Vec<String> {
    let lower = chunk.to_ascii_lowercase();
    let mut title = String::new();
    let mut body = String::new();
    let mut i = 0usize;
    while i < chunk.len() {
        let Some(rel) = lower[i..].find('<') else {
            body.push_str(&chunk[i..]);
            break;
        };
        let at = i + rel;
        body.push_str(&chunk[i..at]);
        let Some(gt_rel) = chunk[at..].find('>') else {
            body.push_str(&chunk[at..]);
            break;
        };
        let gt = at + gt_rel;
        let tag = &lower[at + 1..gt];
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        if name == "summary" && !tag.starts_with('/') {
            // summary 是折叠标题，正文里不要再重复一遍。
            match lower[gt + 1..].find("</summary>") {
                Some(close_rel) => {
                    let close = gt + 1 + close_rel;
                    title = chunk[gt + 1..close].trim().to_string();
                    i = close + "</summary>".len();
                }
                None => {
                    title = chunk[gt + 1..].trim().to_string();
                    i = chunk.len();
                }
            }
            continue;
        }
        if name == "details" || name == "summary" {
            i = gt + 1;
            continue;
        }
        body.push_str(&chunk[at..gt + 1]);
        i = gt + 1;
    }
    let mut out: Vec<String> = Vec::new();
    if !title.is_empty() {
        out.push(String::new());
        out.push(format!("**{}**", title.trim()));
        out.push(String::new());
    }
    for line in body.split('\n') {
        out.push(line.trim_end().to_string());
    }
    while out.first().is_some_and(|l| l.trim().is_empty()) {
        out.remove(0);
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// 已知 HTML 标签的剥壳表：去掉标签本身，保留内部文字。
const HTML_TAGS: &[&str] = &[
    "a", "abbr", "address", "article", "aside", "b", "bdi", "bdo", "big", "blockquote", "body",
    "caption", "center", "cite", "code", "col", "colgroup", "dd", "del", "dfn", "div", "dl", "dt",
    "em", "figcaption", "figure", "font", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6",
    "head", "header", "html", "i", "img", "ins", "kbd", "label", "li", "main", "mark", "nav",
    "noscript", "ol", "p", "picture", "pre", "q", "s", "samp", "section", "small", "source",
    "span", "strike", "strong", "sub", "sup", "table", "tbody", "td", "tfoot", "th", "thead",
    "time", "tr", "tt", "u", "ul", "var", "video", "audio",
];

/// 换行标签要留着（Quiet 会把 `<br>` 读成换行）。
const KEPT_TAGS: &[&str] = &["br", "u"];

fn strip_html_tags(doc: &str) -> String {
    let lines: Vec<&str> = doc.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize)> = None;
    for line in lines {
        if let Some((ch, len)) = fence {
            out.push(line.to_string());
            if fence_close(line, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            out.push(line.to_string());
            continue;
        }
        out.push(map_outside_code(line, &mut strip_tags_in_text));
    }
    out.join("\n")
}

/// 严格识别一个 HTML 标签：`<` + 可选 `/` + ASCII 标签名 +（合法属性表）+ `>`，
/// 标签内部不含 `<` 与换行。返回 (小写标签名, 标签总字节数)。
fn html_tag_span(s: &str) -> Option<(String, usize)> {
    let body = s.strip_prefix('<')?;
    let body = body.strip_prefix('/').unwrap_or(body);
    let name_len = body
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-')
        .count();
    if name_len == 0 || !body.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    let name = body[..name_len].to_ascii_lowercase();
    let after = &body[name_len..];
    let gt = after.find('>')?;
    let tail = &after[..gt];
    if tail.contains(['<', '\n']) || !valid_tag_tail(tail) {
        return None;
    }
    Some((name, s.len() - after.len() + gt + 1))
}

/// 标签名后面只允许 HTML 属性（`name` / `name=value` / `name="value"`）与结尾 `/`。
/// 这样 `a<b && c>d`、`Result<P, E>`、`Map<A, B>` 不会被当成标签删掉。
fn valid_tag_tail(tail: &str) -> bool {
    let mut rest = tail.trim_start_matches(|c: char| c.is_ascii_whitespace());
    if rest.is_empty() || rest == "/" {
        return true;
    }
    loop {
        let bytes = rest.as_bytes();
        let name_len = bytes
            .iter()
            .take_while(|b| {
                b.is_ascii_alphanumeric() || matches!(**b, b'-' | b'_' | b'.' | b':' | b'@')
            })
            .count();
        if name_len == 0 || !bytes[0].is_ascii_alphabetic() {
            return false;
        }
        rest = rest[name_len..].trim_start_matches(|c: char| c.is_ascii_whitespace());
        if rest.is_empty() || rest == "/" {
            return true;
        }
        let Some(after_eq) = rest.strip_prefix('=') else {
            // 布尔属性（`hidden`、`disabled`）
            continue;
        };
        let after_eq = after_eq.trim_start_matches(|c: char| c.is_ascii_whitespace());
        let quote = after_eq.chars().next();
        match quote {
            Some(q @ ('"' | '\'')) => {
                let value = &after_eq[1..];
                let Some(end) = value.find(q) else {
                    return false;
                };
                if value[..end].contains('<') {
                    return false;
                }
                rest = &value[end + 1..];
            }
            Some(_) => {
                let end = after_eq
                    .bytes()
                    .take_while(|b| !b.is_ascii_whitespace() && *b != b'>')
                    .count();
                if end == 0 || after_eq[..end].contains(['<', '"']) {
                    return false;
                }
                rest = &after_eq[end..];
            }
            None => return false,
        }
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
        if rest.is_empty() || rest == "/" {
            return true;
        }
    }
}

fn strip_tags_in_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('<') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        // 不是 HTML 标签（`a<b && c>d`、`$0<i<n$`、`Result<P, E>`）就只吐出这个 `<`。
        let Some((name, len)) = html_tag_span(rest) else {
            out.push('<');
            rest = &rest[1..];
            continue;
        };
        let known = HTML_TAGS.iter().any(|t| *t == name);
        let kept = KEPT_TAGS.iter().any(|t| *t == name);
        if known && !kept {
            rest = &rest[len..];
            continue;
        }
        out.push_str(&rest[..len]);
        rest = &rest[len..];
    }
    out.push_str(rest);
    out
}

/// `<https://…>` / `<mailto:…>` → `[url](url)`。
fn convert_autolinks(doc: &str) -> String {
    let lines: Vec<&str> = doc.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize)> = None;
    for line in lines {
        if let Some((ch, len)) = fence {
            out.push(line.to_string());
            if fence_close(line, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            out.push(line.to_string());
            continue;
        }
        out.push(map_outside_code(line, &mut autolink_in_text));
    }
    out.join("\n")
}

fn autolink_in_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('<') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        let autolink = rest.find('>').and_then(|gt| {
            let inner = &rest[1..gt];
            let is_url = inner.contains("://") || inner.starts_with("mailto:");
            let clean = !inner.is_empty()
                && !inner.contains(|c: char| c.is_whitespace() || c == '<' || c == '>');
            (is_url && clean).then(|| (inner.to_string(), gt))
        });
        match autolink {
            Some((inner, gt)) => {
                let shown = inner.strip_prefix("mailto:").unwrap_or(&inner).to_string();
                out.push('[');
                out.push_str(&shown);
                out.push_str("](");
                out.push_str(&inner);
                out.push(')');
                rest = &rest[gt + 1..];
            }
            // `a < b 且 <https://…>` 里的第一个 `<` 不是自动链接，只推进 1 字节。
            None => {
                out.push('<');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// 常见命名实体与数字实体解码：Quiet 只认 `&#…;`，其余需我们自己落地。
fn decode_entities(doc: &str) -> String {
    let lines: Vec<&str> = doc.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize)> = None;
    for line in lines {
        if let Some((ch, len)) = fence {
            out.push(line.to_string());
            if fence_close(line, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            out.push(line.to_string());
            continue;
        }
        out.push(map_outside_code(line, &mut decode_entities_in_text));
    }
    out.join("\n")
}

fn named_entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "ensp" => ' ',
        "emsp" => ' ',
        "thinsp" => ' ',
        "shy" => '\u{ad}',
        "zwsp" => '\u{200b}',
        "zwj" => '\u{200d}',
        "mdash" => '—',
        "ndash" => '–',
        "hellip" => '…',
        "middot" => '·',
        "bull" => '•',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "deg" => '°',
        "plusmn" => '±',
        "times" => '×',
        "divide" => '÷',
        "micro" => 'µ',
        "laquo" => '«',
        "raquo" => '»',
        "ldquo" => '“',
        "rdquo" => '”',
        "lsquo" => '‘',
        "rsquo" => '’',
        "frac12" => '½',
        "sup2" => '²',
        "sup3" => '³',
        "larr" => '←',
        "rarr" => '→',
        "uarr" => '↑',
        "darr" => '↓',
        "sim" => '~',
        "ne" => '≠',
        "le" => '≤',
        "ge" => '≥',
        _ => return None,
    })
}

fn decode_entities_in_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'&' {
            let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&text[i..i + ch_len]);
            i += ch_len;
            continue;
        }
        let rest = &text[i..];
        if let Some((ch, used)) = numeric_entity(rest) {
            out.push(ch);
            i += used;
            continue;
        }
        let mut matched = false;
        if let Some(semi) = rest[1..].find(';').map(|p| p + 1) {
            if semi <= 12 {
                let name = &rest[1..semi];
                if let Some(ch) = named_entity(name) {
                    out.push(ch);
                    i += semi + 1;
                    matched = true;
                }
            }
        }
        if !matched {
            out.push('&');
            i += 1;
        }
    }
    out
}

fn numeric_entity(s: &str) -> Option<(char, usize)> {
    let body = s.strip_prefix("&#")?;
    let (hex, digits) = match body.strip_prefix(['x', 'X']) {
        Some(h) => (true, h),
        None => (false, body),
    };
    let n = digits
        .bytes()
        .take_while(|b| {
            if hex {
                b.is_ascii_hexdigit()
            } else {
                b.is_ascii_digit()
            }
        })
        .count();
    if n == 0 || n > if hex { 6 } else { 7 } || digits.as_bytes().get(n) != Some(&b';') {
        return None;
    }
    let value = u32::from_str_radix(&digits[..n], if hex { 16 } else { 10 }).ok()?;
    let ch = char::from_u32(value).filter(|c| *c != '\0')?;
    // `&#…;` = 2 个字节 + 可选的 `x`/`X` + 数字 + 分号，少算一个就会留下 `;`。
    Some((ch, 2 + usize::from(hex) + n + 1))
}

// ---------------------------------------------------------------- 分隔线

fn normalize_dividers(doc: &str) -> String {
    let lines: Vec<&str> = doc.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize)> = None;
    for line in lines.iter() {
        if let Some((ch, len)) = fence {
            out.push((*line).to_string());
            if fence_close(line, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            out.push((*line).to_string());
            continue;
        }
        let t = line.trim();
        if is_table_separator(t) {
            out.push((*line).to_string());
            continue;
        }
        if divider_char(t).is_some() {
            out.push("---".to_string());
            continue;
        }
        out.push((*line).to_string());
    }
    out.join("\n")
}

/// 同一字符（可含空格）组成的、Quiet 不认的分隔线：`----`、`****`、`_ _ _ _` 等。
fn divider_char(trimmed: &str) -> Option<char> {
    let mut chars = trimmed.chars().filter(|c| *c != ' ');
    let first = chars.next()?;
    if !matches!(first, '-' | '*' | '_') {
        return None;
    }
    let mut n = 1;
    for c in chars {
        if c != first {
            return None;
        }
        n += 1;
    }
    let recognized = n == 3 || (first == '-' && n == 4);
    if n < 3 || recognized {
        None
    } else {
        Some(first)
    }
}

// ---------------------------------------------------------------- 4 空格缩进代码块

fn fences_for_indented_code(doc: &str) -> String {
    let lines: Vec<&str> = doc.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize)> = None;
    let mut i = 0usize;
    let mut prev_nonblank_list = false;
    while i < lines.len() {
        let line = lines[i];
        if let Some((ch, len)) = fence {
            out.push(line.to_string());
            if fence_close(line, ch, len) {
                fence = None;
            }
            i += 1;
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            out.push(line.to_string());
            i += 1;
            prev_nonblank_list = false;
            continue;
        }
        let indented = indent_width(line) >= 4 && !line.trim().is_empty();
        let prev_blank = out.last().is_none_or(|l| l.trim().is_empty());
        if indented && prev_blank && !prev_nonblank_list {
            let mut end = i;
            while end < lines.len()
                && (lines[end].trim().is_empty() || indent_width(lines[end]) >= 4)
            {
                end += 1;
            }
            while end > i && lines[end - 1].trim().is_empty() {
                end -= 1;
            }
            // 围栏要比内容里最长的反引号串更长，避免被内容提前闭合。
            let fence_line = code_fence_for(&lines[i..end]);
            out.push(fence_line.clone());
            for body in &lines[i..end] {
                out.push(dedent(body).to_string());
            }
            out.push(fence_line);
            i = end;
            prev_nonblank_list = false;
            continue;
        }
        if !line.trim().is_empty() {
            prev_nonblank_list = list_marker(line);
        }
        out.push(line.to_string());
        i += 1;
    }
    out.join("\n")
}

/// Quiet 的链接解析遇到第一个 `)` 就结束，URL 里的括号必须先编码。
fn encode_link_dests(doc: &str) -> String {
    let lines: Vec<&str> = doc.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize)> = None;
    for line in lines {
        if let Some((ch, len)) = fence {
            out.push(line.to_string());
            if fence_close(line, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            out.push(line.to_string());
            continue;
        }
        out.push(encode_dests_in_line(line));
    }
    out.join("\n")
}

fn encode_dests_in_line(line: &str) -> String {
    let code = code_ranges(line);
    // 行内代码里的 `handlers[0](req, res)` 不是链接目标，绝不能被改写。
    let ranges: Vec<Range<usize>> = destination_ranges(line)
        .into_iter()
        .filter(|range| !code.iter().any(|c| c.start < range.end && range.start < c.end))
        .collect();
    if ranges.is_empty() {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + 8);
    let mut cursor = 0usize;
    for range in ranges {
        out.push_str(&line[cursor..range.start]);
        let inner = &line[range.start + 1..range.end - 1];
        let trimmed = inner.trim();
        if trimmed.starts_with('<') {
            out.push('(');
            out.push_str(inner);
            out.push(')');
        } else {
            out.push('(');
            out.push_str(&escape_link_dest(trimmed));
            out.push(')');
        }
        cursor = range.end;
    }
    out.push_str(&line[cursor..]);
    out
}

/// 独占一行的三反引号行内代码（```` ```foo``` ````）会被 Quiet 读成未闭合围栏，
/// 后面的正文全部变成代码。行首插一个零宽空格打断围栏识别，行内代码照旧成立。
fn defuse_triple_backtick_lines(doc: &str) -> String {
    let lines: Vec<&str> = doc.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize)> = None;
    for line in lines {
        if let Some((ch, len)) = fence {
            out.push(line.to_string());
            if fence_close(line, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            out.push(line.to_string());
            continue;
        }
        let t = line.trim_start();
        if is_triple_inline_code(t) {
            let indent = &line[..line.len() - t.len()];
            out.push(format!("{indent}\u{200b}{t}"));
        } else {
            out.push(line.to_string());
        }
    }
    out.join("\n")
}

fn is_triple_inline_code(trimmed: &str) -> bool {
    if trimmed.len() <= 6 || !trimmed.starts_with("```") || !trimmed.ends_with("```") {
        return false;
    }
    let inner = &trimmed[3..trimmed.len() - 3];
    !inner.trim().is_empty() && !inner.contains('`')
}

/// 比内容里任何反引号串都长的围栏（至少 3 个）。
fn code_fence_for(body: &[&str]) -> String {
    let mut longest = 0usize;
    for line in body {
        let mut run = 0usize;
        for ch in line.trim().chars() {
            if ch == '`' {
                run += 1;
                longest = longest.max(run);
            } else {
                run = 0;
            }
        }
    }
    "`".repeat((longest + 1).max(3))
}

fn indent_width(line: &str) -> usize {
    let mut n = 0usize;
    for c in line.chars() {
        match c {
            ' ' => n += 1,
            '\t' => n += 4 - n % 4,
            _ => break,
        }
    }
    n
}

fn dedent(line: &str) -> &str {
    let mut n = 0usize;
    let mut idx = 0usize;
    for c in line.chars() {
        match c {
            ' ' => n += 1,
            '\t' => n += 4 - n % 4,
            _ => break,
        }
        idx += c.len_utf8();
        if n >= 4 {
            break;
        }
    }
    &line[idx.min(line.len())..]
}

fn list_marker(line: &str) -> bool {
    let t = line.trim_start();
    if let Some(c) = t.chars().next() {
        if matches!(c, '-' | '*' | '+') && t[c.len_utf8()..].starts_with(' ') {
            return true;
        }
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 9 {
        return false;
    }
    matches!(
        t.as_bytes().get(digits).copied().map(char::from),
        Some('.') | Some(')')
    ) && t[digits + 1..].starts_with(' ')
}

// ---------------------------------------------------------------- 表格

fn table_cells(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix(['|', '\u{ff5c}']).unwrap_or(t);
    let t = t
        .strip_suffix(['|', '\u{ff5c}'])
        .filter(|x| !x.ends_with('\\'))
        .unwrap_or(t);
    let mut cells = vec![];
    let mut cur = String::new();
    let mut code_run: Option<usize> = None;
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '`' {
            let mut n = 1usize;
            while chars.peek() == Some(&'`') {
                chars.next();
                n += 1;
            }
            match code_run {
                Some(open) if open == n => code_run = None,
                Some(_) => {}
                None => code_run = Some(n),
            }
            for _ in 0..n {
                cur.push('`');
            }
            continue;
        }
        if code_run.is_some() {
            cur.push(c);
            continue;
        }
        match c {
            '\\' if chars.peek().is_some_and(|p| matches!(p, '|' | '\u{ff5c}')) => {
                cur.push('|');
                chars.next();
            }
            '|' | '\u{ff5c}' => cells.push(std::mem::take(&mut cur).trim().to_string()),
            _ => cur.push(c),
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

fn is_table_separator(trimmed: &str) -> bool {
    if !trimmed.contains(['|', '\u{ff5c}']) {
        return false;
    }
    let cells = table_cells(trimmed);
    cells.iter().all(|c| {
        let c = c.trim_matches([':', '\u{ff1a}']);
        !c.is_empty() && c.chars().all(|x| x == '-' || x == '\u{ff0d}')
    })
}

/// 表格单元格里的 `|` / ｜ 会把 Quiet 的列结构劈开：
/// 单元格（代码 span 内）的竖线补 `\|`，Quiet 会在切列后还原成 `|`。
fn protect_table_pipes(doc: &str) -> String {
    let lines: Vec<&str> = doc.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize)> = None;
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        if let Some((ch, len)) = fence {
            out.push(line.to_string());
            if fence_close(line, ch, len) {
                fence = None;
            }
            i += 1;
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            out.push(line.to_string());
            i += 1;
            continue;
        }
        let is_head = line.contains(['|', '\u{ff5c}'])
            && lines
                .get(i + 1)
                .is_some_and(|next| is_table_separator(next.trim()));
        if !is_head {
            out.push(line.to_string());
            i += 1;
            continue;
        }
        out.push(escape_table_row(line));
        i += 1;
        while i < lines.len()
            && !lines[i].trim().is_empty()
            && lines[i].contains(['|', '\u{ff5c}'])
        {
            out.push(escape_table_row(lines[i]));
            i += 1;
        }
    }
    out.join("\n")
}

fn escape_table_row(line: &str) -> String {
    let trimmed = line.trim();
    let indent = &line[..line.len() - line.trim_start().len()];
    let cells = table_cells(trimmed);
    let escaped: Vec<String> = cells.iter().map(|c| escape_table_cell(c)).collect();
    let has_lead = trimmed.starts_with('|') || trimmed.starts_with('\u{ff5c}');
    let has_tail = trimmed.ends_with('|') || trimmed.ends_with('\u{ff5c}');
    let mut body = escaped.join(" | ");
    if has_lead {
        body = format!("| {body}");
    }
    if has_tail {
        body = format!("{body} |");
    }
    format!("{indent}{body}")
}

fn escape_table_cell(cell: &str) -> String {
    let mut out = String::with_capacity(cell.len());
    let bytes = cell.as_bytes();
    let mut i = 0usize;
    let mut code_run: Option<usize> = None;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let mut n = 0usize;
            while i + n < bytes.len() && bytes[i + n] == b'`' {
                n += 1;
            }
            match code_run {
                Some(open) if open == n => code_run = None,
                Some(_) => {}
                None => code_run = Some(n),
            }
            out.push_str(&cell[i..i + n]);
            i += n;
            continue;
        }
        let ch = cell[i..].chars().next().unwrap();
        if ch == '|' || ch == '\u{ff5c}' {
            // 代码里的竖线用 `\|`（Quiet 会在 cell 解析阶段还原成 `|`），
            // 正文里的全角竖线用实体保住全角形态。
            if code_run.is_some() || ch == '|' {
                out.push_str("\\|");
            } else {
                out.push_str("&#65372;");
            }
            i += ch.len_utf8();
            continue;
        }
        if ch == '\\' {
            let next = cell[i + 1..].chars().next();
            if matches!(next, Some('|') | Some('\u{ff5c}')) {
                // 已经转义过的竖线原样保留，避免二次转义。
                out.push('\\');
                out.push(next.unwrap());
                i += 1 + next.unwrap().len_utf8();
                continue;
            }
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

// ---------------------------------------------------------------- 公式

fn looks_like_math(src: &str) -> bool {
    let t = src.trim();
    if t.is_empty() {
        return false;
    }
    if t.contains('\\')
        || t.contains(['=', '^', '_', '+', '−', '×', '÷', '±', '∑', '∫', '√', '≤', '≥', '≠', '→'])
    {
        return true;
    }
    t.chars().any(|c| {
        matches!(
            c,
            'α' | 'β'
                | 'γ'
                | 'δ'
                | 'ε'
                | 'θ'
                | 'λ'
                | 'μ'
                | 'π'
                | 'σ'
                | 'φ'
                | 'ω'
                | 'Δ'
                | 'Σ'
                | 'Ω'
        )
    })
}

fn normalize_math(doc: &str) -> String {
    let lines: Vec<&str> = doc.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize)> = None;
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        if let Some((ch, len)) = fence {
            out.push(line.to_string());
            if fence_close(line, ch, len) {
                fence = None;
            }
            i += 1;
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            out.push(line.to_string());
            i += 1;
            continue;
        }
        if let Some(block) = math_block(&lines, i) {
            out.extend(block.lines);
            i += block.used;
            continue;
        }
        out.push(fix_inline_math(line));
        i += 1;
    }
    out.join("\n")
}

struct MathBlock {
    lines: Vec<String>,
    used: usize,
}

/// 块级公式：`$$`/`\[` 起，闭合定界符独立成行（Quiet 会吞掉与闭合同行的内容）。
fn math_block(lines: &[&str], start: usize) -> Option<MathBlock> {
    let first = lines[start].trim();
    let close = if let Some(rest) = first.strip_prefix("$$") {
        if !rest.is_empty() && rest.ends_with("$$") && rest.len() > 2 {
            // 单行 `$$x$$`：Quiet 自己会读成公式。
            return None;
        }
        if !rest.is_empty() {
            return None;
        }
        "$$"
    } else if let Some(rest) = first.strip_prefix("\\[") {
        if !rest.trim().is_empty() && !rest.trim_end().ends_with("\\]") {
            return None;
        }
        if rest.trim_end().ends_with("\\]") && !rest.trim().is_empty() {
            // 单行 `\[x\]`
            let inner = rest.trim().trim_end_matches("\\]");
            let body = if looks_like_math(inner) {
                format!("$${}$$", fix_math_source(inner.trim()))
            } else {
                format!("[{}]", inner.trim())
            };
            return Some(MathBlock {
                lines: vec![body],
                used: 1,
            });
        }
        if !rest.trim().is_empty() {
            return None;
        }
        "\\]"
    } else {
        return None;
    };
    let mut close_at = None;
    for (offset, line) in lines.iter().enumerate().skip(start + 1) {
        if line.trim_end().ends_with(close) {
            close_at = Some(offset);
            break;
        }
    }
    let close_at = close_at?;
    let mut out = vec!["$$".to_string()];
    for (offset, line) in lines
        .iter()
        .enumerate()
        .take(close_at + 1)
        .skip(start + 1)
    {
        let trimmed = line.trim_end();
        if offset == close_at {
            let prefix = trimmed[..trimmed.len() - close.len()].trim_end();
            if !prefix.trim().is_empty() {
                out.push(fix_math_source(prefix));
            }
            out.push("$$".to_string());
        } else {
            out.push(fix_math_source(trimmed));
        }
    }
    Some(MathBlock {
        lines: out,
        used: close_at - start + 1,
    })
}

/// `\\` 紧跟字母命令时 Quiet 会吃掉一个反斜杠：补成 `\\ \alpha` 保住换行。
fn fix_math_source(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len() + 4);
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let mut run = 0usize;
            while i + run < bytes.len() && bytes[i + run] == b'\\' {
                run += 1;
            }
            // `\` 后面直接跟字母命令时 Quiet 会吃掉一个反斜杠：补空格保住换行。
            let letter_follows = bytes
                .get(i + run)
                .is_some_and(|b| b.is_ascii_alphabetic());
            if run >= 2 && letter_follows {
                out.push_str("\\\\ ");
                i += 2;
            } else {
                for _ in 0..run {
                    out.push('\\');
                }
                i += run;
            }
            continue;
        }
        let ch = src[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// 行内公式：`\(…\)` 转 `$…$`，紧邻汉字时补安全空格，任何价格文本不动。
fn fix_inline_math(line: &str) -> String {
    let ranges = protected_ranges(line);
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len() + 8);
    let mut i = 0usize;
    while i < bytes.len() {
        if in_ranges(&ranges, i) {
            let end = ranges
                .iter()
                .find(|r| r.contains(&i))
                .map(|r| r.end)
                .unwrap_or(bytes.len());
            out.push_str(&line[i..end]);
            i = end;
            continue;
        }
        // `\( … \)`
        if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'(') {
            if let Some(end) = line[i + 2..].find("\\)") {
                let inner = &line[i + 2..i + 2 + end];
                let prev = out.chars().next_back();
                let after = line[i + 2 + end + 2..].chars().next();
                if !inner.trim().is_empty() && looks_like_math(inner) {
                    if !math_boundary(prev) && !out.ends_with(' ') {
                        out.push(' ');
                    }
                    out.push('$');
                    out.push_str(&fix_math_source(inner.trim()));
                    out.push('$');
                    if !math_boundary(after) {
                        out.push(' ');
                    }
                    i += 2 + end + 2;
                    continue;
                }
                if !inner.trim().is_empty() {
                    // 只是转义的方括号：按 CommonMark 还原。
                    out.push('(');
                    out.push_str(inner);
                    out.push(')');
                    i += 2 + end + 2;
                    continue;
                }
            }
        }
        // `\[ … \]` 单行
        if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'[') {
            if let Some(end) = line[i + 2..].find("\\]") {
                let inner = &line[i + 2..i + 2 + end];
                if !inner.trim().is_empty() {
                    if looks_like_math(inner) {
                        out.push_str("$$");
                        out.push_str(&fix_math_source(inner.trim()));
                        out.push_str("$$");
                    } else {
                        out.push('[');
                        out.push_str(inner);
                        out.push(']');
                    }
                    i += 2 + end + 2;
                    continue;
                }
            }
        }
        if bytes[i] == b'$' {
            if let Some((consumed, inner, delim_len, pad_before, pad_after)) =
                match_inline_math(&out, line, i)
            {
                if pad_before && !out.ends_with(' ') {
                    out.push(' ');
                }
                out.push_str(&line[i..i + delim_len]);
                out.push_str(&fix_math_source(inner));
                out.push_str(&line[i + delim_len + inner.len()..i + consumed]);
                if pad_after {
                    out.push(' ');
                }
                i += consumed;
                continue;
            }
        }
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Quiet 的行内公式识别规则；只把「差一个边界空格」的情形补齐。
fn match_inline_math<'a>(
    out: &str,
    line: &'a str,
    at: usize,
) -> Option<(usize, &'a str, usize, bool, bool)> {
    let rest = &line[at..];
    let prev = out.chars().next_back();
    let prev_ok = math_boundary(prev) && !out.ends_with('\\');
    for delim in ["$$", "$"] {
        if !rest.starts_with(delim) {
            continue;
        }
        if rest[delim.len()..].starts_with('$') {
            continue;
        }
        let body = &rest[delim.len()..];
        let Some(end) = body.find(delim) else {
            continue;
        };
        let inner = &body[..end];
        let after = body[end + delim.len()..].chars().next();
        let trimmed = inner.trim();
        if trimmed.is_empty() || inner.starts_with(' ') || after == Some('$') {
            continue;
        }
        if inner.contains('\n') || inner.ends_with(char::is_whitespace) {
            continue;
        }
        // 公式里不会出现汉字（除非是有 `\text{}` 的复杂式子，宁可不动）。
        if inner.chars().any(is_cjk) {
            continue;
        }
        // `$PATH:$HOME`、`$HOME` 是环境变量，不是公式。
        if looks_like_env_var(inner) {
            continue;
        }
        // `$5/mo`、`$5/mo-$10/mo`、`Plan A ($5/mo)`：数字开头的价格/单位不动。
        if inner.starts_with(|c: char| c.is_ascii_digit()) && !looks_like_numeric_math(inner) {
            continue;
        }
        // 价格：`$5`、`$5.00`；带运算符的才当公式。
        if delim == "$"
            && inner.starts_with(|c: char| c.is_ascii_digit())
            && !is_numeric_math(inner)
        {
            continue;
        }
        let after_ok = math_boundary(after);
        if !prev_ok && prev.is_some_and(|c| c == '\\') {
            continue;
        }
        let consumed = delim.len() * 2 + end;
        return Some((consumed, inner, delim.len(), !prev_ok, !after_ok));
    }
    None
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x3000..=0x303f | 0xff00..=0xffef)
}

/// `PATH:`、`HOME`：全大写标识符（或带冒号）是环境变量。
fn looks_like_env_var(inner: &str) -> bool {
    let trimmed = inner.trim();
    let id = trimmed.trim_end_matches(':');
    if id.chars().count() < 2 {
        return false;
    }
    id.chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && !id.chars().all(|c| c.is_ascii_digit())
}

/// 数字开头的 `$…$` 只有在全是数字/运算符时才算公式；带字母或单位的一律当价格。
fn looks_like_numeric_math(inner: &str) -> bool {
    inner.chars().all(|c| {
        c.is_ascii_digit()
            || c.is_whitespace()
            || "^_+-*/=<>.,()[]{}|\\'×÷±".contains(c)
    })
}

fn is_numeric_math(src: &str) -> bool {
    src.contains('\\')
        || src.contains('=')
        || src.contains('+')
        || src.contains('/')
        || src.contains('×')
        || src.contains('÷')
}

// ---------------------------------------------------------------- wiki 链接

/// 非代码区的 `[[…]]` 会被 Quiet 当内部链接查库，查不到直接中止导入：转义首括号。
fn neutralize_wiki_links(doc: &str) -> String {
    let lines: Vec<&str> = doc.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize)> = None;
    for line in lines {
        if let Some((ch, len)) = fence {
            out.push(line.to_string());
            if fence_close(line, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            out.push(line.to_string());
            continue;
        }
        let ranges = protected_ranges(line);
        let bytes = line.as_bytes();
        let mut buf = String::with_capacity(line.len() + 4);
        let mut i = 0usize;
        while i < bytes.len() {
            if in_ranges(&ranges, i) {
                let end = ranges
                    .iter()
                    .find(|r| r.contains(&i))
                    .map(|r| r.end)
                    .unwrap_or(bytes.len());
                buf.push_str(&line[i..end]);
                i = end;
                continue;
            }
            if bytes[i] == b'[' && bytes.get(i + 1) == Some(&b'[') && !buf.ends_with('\\') {
                buf.push_str("\\[");
                i += 1;
                continue;
            }
            let ch = line[i..].chars().next().unwrap();
            buf.push(ch);
            i += ch.len_utf8();
        }
        out.push(buf);
    }
    out.join("\n")
}

// ---------------------------------------------------------------- 批注 / 备注

/// 高亮引文与批注：统一换行、中和 `[[…]]`、避免被 Quiet 当 Callout。
pub(crate) fn sanitize_quiet_annotation(text: &str) -> String {
    let text = normalize_newlines(text);
    let text = neutralize_wiki_links(&text);
    let text = neutralize_wiki_links(&text);
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    let mut lines = text.split('\n');
    let first = lines.next().unwrap_or("");
    let mut out: Vec<String> = Vec::new();
    out.push(defuse_callout(first));
    for line in lines {
        out.push(escape_block_start(line.trim_end()));
    }
    out.join("\n")
}

/// 引文首行防止被 Quiet 读成 Callout（`> [!NOTE]` / `> 💡 文本`）。
pub(crate) fn defuse_callout(line: &str) -> String {
    let t = line.trim_start();
    if t.starts_with('\u{200b}') || t.starts_with("\\[!") {
        return line.to_string();
    }
    if t.starts_with("[!") {
        return format!("\\{t}");
    }
    let head: String = t.chars().take_while(|c| *c != ' ').collect();
    // Quiet 用 `crate::emoji::is_emoji` 判断：单个 emoji 且不带字母/汉字。
    let emoji = !head.is_empty()
        && head.chars().count() <= 3
        && !head.chars().any(|c| c.is_alphanumeric());
    if let Some(_space) = t[head.len()..].strip_prefix(' ') {
        // Quiet 只在 `> 💡 文本`（emoji + 空格）时才当 Callout：插入零宽空格打断它。
        if emoji {
            return format!("\u{200b}{t}");
        }
    }
    line.to_string()
}

/// 备注/批注续行：以 Markdown 块语法开头的行补转义，避免污染章节大纲。
pub(crate) fn escape_block_start(line: &str) -> String {
    let t = line.trim_end();
    if t.trim().is_empty() {
        return String::new();
    }
    let trimmed = t.trim_start();
    let lead = &t[..t.len() - trimmed.len()];
    let first = trimmed.chars().next().unwrap_or(' ');
    let starts_block = matches!(first, '#' | '>' | '-' | '*' | '+' | '|')
        || (first.is_ascii_digit()
            && trimmed.find(['.', ')']).is_some_and(|dot| {
                trimmed[..dot].bytes().all(|b| b.is_ascii_digit())
                    && trimmed[dot + 1..].starts_with(' ')
            }))
        || trimmed.starts_with("[!")
        || trimmed.starts_with("```")
        || trimmed.starts_with("$$");
    if starts_block {
        format!("{lead}\\{trimmed}")
    } else {
        t.to_string()
    }
}

/// 备注正文：逐行防御块语法并中和 wiki 链接。
pub(crate) fn sanitize_quiet_block_text(text: &str) -> String {
    let text = normalize_newlines(text);
    let text = neutralize_wiki_links(&text);
    text.split('\n')
        .map(escape_block_start)
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------- 收尾

fn collapse_blank_lines(doc: &str) -> String {
    let ends_with_newline = doc.ends_with('\n');
    let mut out: Vec<&str> = Vec::new();
    let mut prev_blank = false;
    for line in doc.split('\n') {
        let blank = line.trim().is_empty();
        if blank {
            if prev_blank || out.is_empty() {
                continue;
            }
            out.push("");
            prev_blank = true;
        } else {
            out.push(line);
            prev_blank = false;
        }
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    let mut text = out.join("\n");
    if ends_with_newline && !text.is_empty() {
        text.push('\n');
    }
    text
}

/// 链接目标里的 `)` 需要编码，否则 Quiet 的 `](…)` 解析会截断。
/// 本地文件路径里的空格保持原样：导出前会把它换成无空格暂存路径。
pub(crate) fn escape_link_dest(url: &str) -> String {
    let local = looks_like_local_path(url);
    let mut out = String::with_capacity(url.len() + 4);
    for ch in url.trim().chars() {
        match ch {
            ')' => out.push_str("%29"),
            '(' => out.push_str("%28"),
            ' ' if !local => out.push_str("%20"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            c => out.push(c),
        }
    }
    out
}

fn looks_like_local_path(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with('/') || lower.starts_with("file:") || lower.starts_with("\\\\") {
        return true;
    }
    let bytes = lower.as_bytes();
    // `C:\…` / `C:/…`：盘符 + 分隔符才算本地路径，`https://` 不算。
    bytes.len() > 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

/// 标题是否可安全地整行去掉（正文开头重复的 `# 标题`）。
pub(crate) fn heading_level(line: &str) -> Option<(usize, String)> {
    let t = line.trim_start();
    let hashes = t.chars().take_while(|&c| c == '#').count();
    if hashes == 0 {
        return None;
    }
    let rest = &t[hashes..];
    if !rest.starts_with(' ') {
        return None;
    }
    Some((hashes, rest.trim().trim_end_matches('#').trim().to_string()))
}

/// 把正文里所有标题整体降级（避免大纲层级倒挂），或去掉与标题重复的首行。
pub(crate) fn fix_heading_levels(body: &str, doc_title: &str, demote: bool) -> String {
    if !demote {
        return body.to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for line in body.split('\n') {
        if let Some((ch, len)) = fence {
            lines.push(line.to_string());
            if fence_close(line, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            lines.push(line.to_string());
            continue;
        }
        match heading_level(line) {
            Some((level, text)) => {
                // 与文档标题重复的 h1 也一起降级：文字仍是正文的一部分，只是不再抢大纲一级。
                let _ = doc_title;
                let next = (level + 1).min(6);
                lines.push(format!("{} {}", "#".repeat(next), text));
            }
            None => lines.push(line.to_string()),
        }
    }
    collapse_blank_lines(&lines.join("\n"))
}

/// 解码 `&name;` / `&#123;` / `&#x1F;`，返回字符与消耗的字节数。
pub(crate) fn decode_entity_at(text: &str) -> Option<(char, usize)> {
    if !text.starts_with('&') {
        return None;
    }
    if let Some((ch, used)) = numeric_entity(text) {
        return Some((ch, used));
    }
    let semi = text[1..].find(';').map(|pos| pos + 1)?;
    if semi > 12 {
        return None;
    }
    let name = &text[1..semi];
    named_entity(name).map(|ch| (ch, semi + 1))
}

/// 把一段网页 HTML 展开成 Quiet 能读的纯文本/Markdown（详情块、上标、实体等）。
pub(crate) fn prepare_html_fragment(html: &str) -> String {
    let text = prepare_quiet_markdown(html);
    text.lines()
        .map(|line| {
            let line = line.trim();
            // `<summary>` 会被展开成 `**标题**`；DocxXML 里不该出现字面星号。
            line.strip_prefix("**")
                .and_then(|line| line.strip_suffix("**"))
                .unwrap_or(line)
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prep(md: &str) -> String {
        prepare_quiet_markdown(md)
    }

    #[test]
    fn neutralizes_wiki_links_outside_code() {
        let got = prep("前后 [[页面]] 还有\n\n`[[代码里]]`\n\n```\n[[围栏里]]\n```\n");
        assert!(got.contains("\\[[页面]]"), "{got}");
        assert!(got.contains("`[[代码里]]`"), "{got}");
        assert!(got.contains("[[围栏里]]"), "{got}");
        assert!(!got.contains(" [[]]"), "{got}");
    }

    #[test]
    fn closes_display_math_on_its_own_line() {
        let got = prep("$$\na=1\nb=2$$\n");
        assert_eq!(got, "$$\na=1\nb=2\n$$\n");
        let got = prep("$$\nx+y$$\n");
        assert_eq!(got, "$$\nx+y\n$$\n");
        // 单行公式保持原样
        assert_eq!(prep("$$x+y$$\n"), "$$x+y$$\n");
    }

    #[test]
    fn patches_double_backslash_before_commands() {
        // `\\alpha`：Quiet 会吃掉一个反斜杠，补空格后换行保住
        let got = prep("$$\n\\begin{aligned}a&=1\\\\alpha b&=2\\end{aligned}\n$$\n");
        assert!(got.contains("\\\\ alpha"), "{got}");
        // `\\` + `\\alpha` 命令：补成 `\\\\ \\alpha`
        let got = prep("$$\na\\\\\\alpha\n$$\n");
        assert!(got.contains("\\\\ \\alpha"), "{got}");
        // 已经有空格的不要重复补
        let got = prep("$$\na\\\\ \\alpha\n$$\n");
        assert_eq!(got.matches("\\\\ ").count(), 1, "{got}");
    }

    #[test]
    fn pads_inline_math_next_to_cjk_but_keeps_prices() {
        let got = prep("公式$E=mc^2$如图");
        assert_eq!(got, "公式 $E=mc^2$ 如图");
        assert_eq!(prep("价格 $5-$10 与 $5/mo 共 $12"), "价格 $5-$10 与 $5/mo 共 $12");
        assert_eq!(prep("代码 `$PATH` 不变"), "代码 `$PATH` 不变");
        assert_eq!(prep("连接 [x](https://a.com/$ref) 不变"), "连接 [x](https://a.com/$ref) 不变");
    }

    #[test]
    fn converts_latex_paren_delimiters() {
        assert_eq!(prep("前 \\(x+y\\) 后"), "前 $x+y$ 后");
        assert_eq!(prep("公式 \\(a_1=b\\) 结束"), "公式 $a_1=b$ 结束");
        assert_eq!(prep("引用 \\[1\\] 编号"), "引用 [1] 编号");
    }

    #[test]
    fn protects_pipes_inside_table_cells() {
        let got = prep("| 命令 | 说明 |\n| --- | --- |\n| `a | b` | 管道 |\n| `x ｜ y` | 全角 |\n");
        assert!(got.contains("`a \\| b`"), "{got}");
        assert!(got.contains("`x \\| y`"), "{got}");
        assert_eq!(table_cells(&got.lines().nth(2).unwrap()).len(), 2, "{got}");
    }

    #[test]
    fn keeps_well_formed_table_rows() {
        let got = prep("| 列 | 列 |\n| --- | --- |\n| a | 正文 |\n");
        assert_eq!(got, "| 列 | 列 |\n| --- | --- |\n| a | 正文 |\n");
        // 二次清洗要幂等
        assert_eq!(prep(&got), got);
    }

    #[test]
    fn converts_indented_code_to_fence() {
        let got = prep("段落\n\n    echo hi\n    echo two\n\n后文\n");
        assert!(got.contains("```\necho hi\necho two\n```"), "{got}");
        // 列表里的缩进内容不动
        let list = "- 一\n\n    - 二\n";
        assert_eq!(prep(list), list);
    }

    #[test]
    fn unwraps_details_and_entities() {
        let got = prep("<details><summary>更多</summary>细节 &amp; 其他</details>\n");
        assert!(got.contains("**更多**"), "{got}");
        assert!(got.contains("细节 & 其他"), "{got}");
        assert!(!got.contains("<details"), "{got}");
        assert_eq!(prep("a &mdash; b &hellip; c &nbsp;d"), "a — b … c  d");
        assert_eq!(prep("`&amp;` 保留"), "`&amp;` 保留");
    }

    #[test]
    fn defuses_standalone_triple_backtick_inline_code() {
        let got = prep("说明\n\n```foo```\n\n后文\n");
        assert!(got.contains("\u{200b}```foo```"), "{got}");
        // 正常围栏不受影响
        assert_eq!(prep("```rust\nfn a() {}\n```\n"), "```rust\nfn a() {}\n```\n");
    }

    #[test]
    fn normalizes_oversized_dividers() {
        assert_eq!(prep("a\n\n-------\n\nb"), "a\n\n---\n\nb");
        assert_eq!(prep("a\n\n****\n\nb"), "a\n\n---\n\nb");
        assert_eq!(prep("a\n\n---\n\nb"), "a\n\n---\n\nb");
    }

    #[test]
    fn expands_autolinks_and_reference_links() {
        assert_eq!(prep("见 <https://e.com/a> 处"), "见 [https://e.com/a](https://e.com/a) 处");
        let got = prep("[文字][ref] 与 [ref][]\n\n[ref]: https://e.com/t\n");
        assert_eq!(got, "[文字](https://e.com/t) 与 [ref](https://e.com/t)\n");
    }

    #[test]
    fn leaves_code_untouched() {
        let md = "```md\n[[a]] $x$ $$y$$ @#$%&amp; <b>\n```\n";
        assert_eq!(prep(md), md);
    }

    #[test]
    fn strips_html_shells_but_keeps_them_in_code() {
        assert_eq!(prep("E=mc<sup>2</sup>"), "E=mc2");
        assert_eq!(prep("<mark>重点</mark>"), "重点");
        assert_eq!(prep("`` `<mark>` ``"), "`` `<mark>` ``");
    }

    #[test]
    fn defuses_callouts_in_annotations() {
        assert_eq!(sanitize_quiet_annotation("[!NOTE] 引用"), "\\[!NOTE] 引用");
        assert_eq!(sanitize_quiet_annotation("💡 提示"), "\u{200b}💡 提示");
        assert_eq!(sanitize_quiet_annotation("普通 <https://x> 文字"), "普通 <https://x> 文字");
    }

    #[test]
    fn escapes_block_start_of_annotation_continuation() {
        let got = sanitize_quiet_annotation("第一行\n# 不是标题\n- 不是列表");
        assert_eq!(got, "第一行\n\\# 不是标题\n\\- 不是列表");
        // `3.14`、`2024。` 这类不是列表项，不该补转义
        assert_eq!(sanitize_quiet_annotation("第一行\n3.14 是圆周率"), "第一行\n3.14 是圆周率");
        assert_eq!(sanitize_quiet_annotation("第一行\n2024。今天"), "第一行\n2024。今天");
    }

    #[test]
    fn decodes_hex_entities_without_leaving_semicolon() {
        assert_eq!(prep("&#x4E2D;"), "中");
        assert_eq!(prep("&#X41;"), "A");
        assert_eq!(prep("&#20013;"), "中");
        assert_eq!(prep("a &#x27; b"), "a ' b");
        assert_eq!(prep("&#x1F600;!"), "😀!");
    }

    #[test]
    fn keeps_inline_code_out_of_link_encoding() {
        for md in [
            "`handlers[0](req, res)`",
            "`f[i](a (b))`",
            "`[x](https://a.com/a (1))`",
        ] {
            assert_eq!(prep(md), md, "行内代码被改写：{md}");
        }
        // 真正的链接目标仍要编码括号
        let got = prep("[x](https://a.com/a (1))");
        assert!(got.contains("%28"), "{got}");
        assert!(got.contains("%29"), "{got}");
    }

    #[test]
    fn does_not_mistake_generics_and_comparisons_for_html() {
        // 泛型/比较式不是 HTML 标签
        assert_eq!(prep("Result<P, E>"), "Result<P, E>");
        assert_eq!(prep("Map<A, B>"), "Map<A, B>");
        assert_eq!(prep("a<b && c>d"), "a<b && c>d");
        assert_eq!(prep("$0<i<n$"), "$0<i<n$");
        // 一个未闭合的 `<` 不能吞掉后面的正常标签
        assert_eq!(prep("x < y，E=mc<sup>2</sup>"), "x < y，E=mc2");
        assert_eq!(
            prep("a < b 且 <https://example.com>"),
            "a < b 且 [https://example.com](https://example.com)"
        );
        // 真实标签照旧剥壳，代码里不动
        assert_eq!(prep("<mark>重点</mark>"), "重点");
        assert_eq!(prep("<div class=\"x\"><span>文</span></div>"), "文");
        assert_eq!(prep("`<mark>`"), "`<mark>`");
    }

    #[test]
    fn inline_details_example_does_not_swallow_the_document() {
        let md = "`` `<details>` ``\n\n后面的正文\n";
        assert_eq!(prep(md), md);
        let inline = "说明 `<details>` 用法\n\n之后\n";
        assert_eq!(prep(inline), inline);
        // 没有闭合标签时只处理这一行，不吞全文
        let got = prep("单个 <details>\n\n后文还在\n");
        assert!(got.contains("后文还在"), "{got}");
        assert!(!got.contains("<details>"), "{got}");
    }

    #[test]
    fn keeps_non_reference_bracket_lines() {
        // 中文注释、纯数字说明不是引用定义
        assert_eq!(prep("[注]: 说明文字\n"), "[注]: 说明文字\n");
        assert_eq!(prep("[1]: 解释\n"), "[1]: 解释\n");
        // 定义行没被引用就不删
        let got = prep("[ref]: https://e.com/t\n\n正文没有引用\n");
        assert!(got.contains("[ref]: https://e.com/t"), "{got}");
        // 被引用才删并展开
        let got = prep("[文字][ref]\n\n[ref]: https://e.com/t\n");
        assert_eq!(got, "[文字](https://e.com/t)\n");
        // 4 空格缩进是代码，不是定义
        let got = prep("段落\n\n    注：[a]: https://e.com\n\n后文\n");
        assert!(got.contains("[a]: https://e.com"), "{got}");
    }

    #[test]
    fn never_touches_prices_or_env_vars() {
        for md in [
            "$5/mo-$10/mo",
            "Plan A ($5/mo) vs Plan B ($10/mo)",
            "$PATH:$HOME",
            "环境变量$PATH和$HOME目录",
            "共 $12 元",
        ] {
            assert_eq!(prep(md), md, "价格/环境变量被改写：{md}");
        }
        // 真公式仍要补空格
        assert_eq!(prep("中文$E=mc^2$如图"), "中文 $E=mc^2$ 如图");
        assert_eq!(prep("变量$x$与$a_1=b$"), "变量 $x$ 与 $a_1=b$");
    }

    #[test]
    fn picks_a_fence_longer_than_the_code() {
        let got = prep("段落\n\n    echo hi\n    ```js\n    console.log(1)\n\n后文\n");
        assert!(got.starts_with("段落\n\n````"), "{got}");
        assert!(
            got.contains("````\necho hi\n```js\nconsole.log(1)\n````"),
            "{got}"
        );
    }

    #[test]
    fn encodes_paren_in_link_dest() {
        assert_eq!(escape_link_dest("https://e.com/a_(b)"), "https://e.com/a_%28b%29");
        assert_eq!(escape_link_dest("https://e.com/a b"), "https://e.com/a%20b");
        // 本地文件路径的空格留给导出前的暂存处理
        assert_eq!(
            escape_link_dest("C:\\Users\\Alice Smith\\pic (1).png"),
            "C:\\Users\\Alice Smith\\pic %281%29.png"
        );
    }

    #[test]
    fn fixes_heading_inversion() {
        let body = "# 文章标题\n\n正文\n\n## 小节\n";
        assert_eq!(
            fix_heading_levels(body, "文章标题", true),
            "## 文章标题\n\n正文\n\n### 小节\n"
        );
    }
}
