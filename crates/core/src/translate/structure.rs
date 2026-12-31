//! 结构感知翻译模型：表格/列表/标题/引用/段落的翻译单元、行内保护与结构化 Markdown 还原。
//!
//! 本模块只做纯逻辑（无网络、无 GPUI），供核心切块/管线、导出与桌面端展示共用。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::text_hash;

/// 缓存切块/提示词/schema 版本：变更切块或行内保护规则时递增。
pub const TRANSLATION_SCHEMA_VERSION: &str = "v3-structure";
/// AI 提示词版本（与 schema 一同纳入缓存源哈希）。
pub const TRANSLATION_PROMPT_VERSION: &str = "preserve-md-v3";
/// 单次请求单元的最大字符数（超出按句子/空白分片，避免免费 Google GET URL 过长与 AI 截断）。
pub const MAX_UNIT_CHARS: usize = 900;

/// 带版本前缀的源文本哈希，写入缓存 `source_hash` 并用于加载时校验。
pub fn versioned_source_hash(source_text: &str) -> String {
    format!(
        "{}:{}:{}:{}",
        TRANSLATION_SCHEMA_VERSION,
        TRANSLATION_PROMPT_VERSION,
        text_hash(source_text),
        source_text.chars().count()
    )
}

/// 缓存记录是否来自当前 schema 与完全一致的源文本。
pub fn record_matches_source(record_hash: &str, source_text: &str) -> bool {
    if record_hash.is_empty() {
        // 兼容只实现旧 load_translations 的测试内存缓存（无 source_hash 字段）。
        return true;
    }
    record_hash == versioned_source_hash(source_text)
}

/// 缓存记录当前版本前缀（导出/标题查询过滤旧行用）。
pub fn current_source_hash_prefix() -> String {
    format!(
        "{}:{}:",
        TRANSLATION_SCHEMA_VERSION, TRANSLATION_PROMPT_VERSION
    )
}

/// 翻译单元类别。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitKind {
    /// 普通段落。
    Paragraph,
    /// 标题。
    Heading,
    /// 表格单元格。
    TableCell,
    /// 列表项。
    ListItem,
    /// 引用块内一行。
    QuoteLine,
    /// 文章标题。
    Title,
}

/// 一个稳定翻译单元（缓存与请求的最小粒度）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationUnit {
    /// 稳定单元 ID：段落/标题为 `bN`，表格为 `bN:rR:cC`，列表为 `bN:iI`，引用为 `bN:qQ`。
    pub id: String,
    /// 所属顶层块 ID。
    #[serde(default)]
    pub block_id: String,
    /// 单元类型。
    pub kind: UnitKind,
    /// 可翻译源文本（保留行内 Markdown，管线内做占位保护）。
    pub source: String,
    /// 是否进入翻译请求。
    #[serde(default = "default_true")]
    pub translatable: bool,
    /// 列表/引用局部前缀（如 `- `、`1. `、`> `）。
    #[serde(default)]
    pub marker: String,
    /// 前导缩进（空格/Tab）。
    #[serde(default)]
    pub indent: String,
    /// 表格行号（从 0 开始；表头为 0）。
    #[serde(default)]
    pub row: usize,
    /// 表格列号（从 0 开始）。
    #[serde(default)]
    pub col: usize,
    /// 任务列表状态（`Some(false)` = 未完成，`Some(true)` = 已完成）。
    #[serde(default)]
    pub task: Option<bool>,
    /// 上下文提示（如列表深度/表头列名）。
    #[serde(default)]
    pub context: String,
}

fn default_true() -> bool {
    true
}

/// 表格单元槽位。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableSlot {
    /// 原始单元格 Markdown（已 trim，保留转义 `\|` 与行内语法）。
    #[serde(default)]
    pub text: String,
    /// 对应翻译单元 ID；空单元格为 `None`。
    #[serde(default)]
    pub unit_id: Option<String>,
}

/// 表格结构。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableMeta {
    /// 各列对齐标记（`---` / `:--` / `--:` / `:-:`）。
    #[serde(default)]
    pub align: Vec<String>,
    /// 行列表（第 0 行为表头）。
    #[serde(default)]
    pub rows: Vec<Vec<TableSlot>>,
}

/// 列表项结构。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListItemMeta {
    /// 缩进（空格/Tab 原样）。
    #[serde(default)]
    pub indent: String,
    /// 列表标记（如 `- `、`* `、`1. `）。
    #[serde(default)]
    pub marker: String,
    /// 任务复选框状态（若为任务项）。
    #[serde(default)]
    pub task: Option<bool>,
    /// 单元 ID；仅子列表行等不可译项为 `None`。
    #[serde(default)]
    pub unit_id: Option<String>,
    /// 该项原始文本（去掉标记与复选框）。
    #[serde(default)]
    pub text: String,
}

/// 列表结构。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListMeta {
    /// 列表项（含嵌套缩进与标记）。
    #[serde(default)]
    pub items: Vec<ListItemMeta>,
}

/// 引用块的一行。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteLineMeta {
    /// 引用与其内列表前缀（如 `> `、`> - `、`>   `）。
    #[serde(default)]
    pub prefix: String,
    /// 行内容（已去掉前缀）；代码/空行为空。
    #[serde(default)]
    pub text: String,
    /// 对应翻译单元 ID；空行与代码行为 `None`。
    #[serde(default)]
    pub unit_id: Option<String>,
    /// 是否引用内代码/围栏内容（保留原样，不翻译）。
    #[serde(default)]
    pub code: bool,
}

/// 引用块结构。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteMeta {
    /// 引用块各行（含引用前缀与内部代码行）。
    #[serde(default)]
    pub lines: Vec<QuoteLineMeta>,
}

/// 判断块级/列表/引用文本是否应跳过翻译（纯 URL、纯公式、纯行内代码、纯图片等）。
/// 表格单元与列表/标题/引用的非空项由调用方显式送入翻译；只有空单元跳过。
pub fn should_skip_unit_text(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() {
        return true;
    }
    if super::should_skip_text(t) {
        return true;
    }
    // 纯 HTML 标签单元格（如 `<br>`）也跳过，避免误译标签。
    if t.starts_with('<')
        && t.ends_with('>')
        && t.matches('<').count() == t.matches('>').count()
    {
        return true;
    }
    false
}

/// 拆表格行单元格：支持转义 `\|`、行内代码中的 `|`。
pub fn split_table_row(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut chars = t.chars().peekable();
    let mut in_code_ticks = 0usize;
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if chars.peek() == Some(&'|') {
                // 保留转义竖线供 Markdown 渲染识别，但不当作单元格分隔。
                cur.push('\\');
                cur.push(chars.next().unwrap());
                continue;
            }
            cur.push(ch);
            continue;
        }
        if ch == '`' {
            let mut run = 1usize;
            while chars.peek() == Some(&'`') {
                chars.next();
                run += 1;
            }
            if in_code_ticks == 0 {
                in_code_ticks = run;
            } else if in_code_ticks == run {
                in_code_ticks = 0;
            }
            for _ in 0..run {
                cur.push('`');
            }
            continue;
        }
        if ch == '|' && in_code_ticks == 0 {
            cells.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

fn is_table_separator_row(cells: &[String]) -> bool {
    if cells.is_empty() {
        return false;
    }
    cells.iter().all(|cell| {
        let t = cell.trim();
        !t.is_empty()
            && t.chars().any(|c| c == '-')
            && t.chars().all(|c| matches!(c, '-' | ':' | ' ' | '\t'))
    })
}

fn table_alignments(cells: &[String]) -> Vec<String> {
    cells
        .iter()
        .map(|cell| {
            let t = cell.trim();
            let left = t.starts_with(':');
            let right = t.ends_with(':');
            match (left, right) {
                (true, true) => "center".to_string(),
                (true, false) => "left".to_string(),
                (false, true) => "right".to_string(),
                _ => "none".to_string(),
            }
        })
        .collect()
}

fn alignment_marker(align: &str) -> &'static str {
    match align {
        "left" => ":---",
        "right" => "---:",
        "center" => ":---:",
        _ => "---",
    }
}

/// 解析表格块原始 Markdown；非法/非表格返回 `None`。
pub fn parse_table_rows(raw: &str) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    let lines: Vec<&str> = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return None;
    }
    if !lines.iter().all(|l| l.contains('|')) {
        return None;
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut align: Vec<String> = Vec::new();
    let mut had_separator = false;
    for line in lines {
        let cells = split_table_row(line);
        if is_table_separator_row(&cells) {
            had_separator = true;
            if align.is_empty() {
                align = table_alignments(&cells);
            }
            continue;
        }
        rows.push(cells);
    }
    if rows.is_empty() || !had_separator {
        return None;
    }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return None;
    }
    align.resize(cols, "none".to_string());
    for row in &mut rows {
        row.resize(cols, String::new());
    }
    Some((align, rows))
}

/// 从引用行剥离 `>` 前缀并保留前缀原文（支持多层 `> > `）。
pub fn split_quote_prefix(line: &str) -> Option<(String, &str)> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with('>') {
        return None;
    }
    let indent_len = line.len() - trimmed.len();
    let mut prefix = String::from(&line[..indent_len]);
    let mut rest = trimmed;
    loop {
        if let Some(after) = rest.strip_prefix('>') {
            prefix.push('>');
            if let Some(after_space) = after.strip_prefix(' ') {
                prefix.push(' ');
                rest = after_space;
            } else {
                rest = after;
            }
        } else {
            break;
        }
        if !rest.starts_with('>') {
            break;
        }
    }
    Some((prefix, rest.trim_start()))
}

/// 列表项行解析结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedListItem {
    /// 行首缩进。
    pub indent: String,
    /// 列表标记（`- ` / `1. ` / `- [ ] ` 前的标记）。
    pub marker: String,
    /// 任务列表状态。
    pub task: Option<bool>,
    /// 项文本（去掉标记与复选框）。
    pub text: String,
}

/// 解析单行为列表项（无序/有序/任务列表）；非列表项返回 `None`。
pub fn parse_list_item_line(line: &str) -> Option<ParsedListItem> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let indent = &line[..line.len() - trimmed.len()];
    let marker_char_len = if trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("+ ")
    {
        2usize
    } else {
        let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 {
            return None;
        }
        let after = &trimmed[digits..];
        if after.starts_with(". ") || after.starts_with(") ") {
            digits + 2
        } else {
            return None;
        }
    };
    let rest = &trimmed[marker_char_len..];
    let (task, text) = parse_task_marker(rest);
    Some(ParsedListItem {
        indent: indent.to_string(),
        marker: trimmed[..marker_char_len].to_string(),
        task,
        text: text.trim().to_string(),
    })
}

fn parse_task_marker(rest: &str) -> (Option<bool>, &str) {
    let bytes = rest.as_bytes();
    if bytes.len() >= 4
        && bytes[0] == b'['
        && bytes[2] == b']'
        && (bytes[3] == b' ' || bytes[3] == b'\t')
    {
        let checked = match bytes[1] {
            b' ' => Some(false),
            b'x' | b'X' => Some(true),
            _ => None,
        };
        if let Some(done) = checked {
            return (Some(done), &rest[4..]);
        }
    }
    (None, rest)
}

/// 判断一行是否是引用式链接定义 `[id]: url`（保留定义不翻译）。
pub fn is_link_definition_line(line: &str) -> bool {
    let t = line.trim_start();
    if !t.starts_with('[') {
        return false;
    }
    let Some(close) = t.find("]:") else {
        return false;
    };
    if close <= 1 {
        return false;
    }
    let label = &t[1..close];
    if label.contains(']') || label.is_empty() {
        return false;
    }
    let rest = t[close + 2..].trim();
    !rest.is_empty()
}

/// 解析列表块：返回每个列表项；缩进续行并入前一项文本。
pub fn parse_list_items(raw: &str) -> Vec<ParsedListItem> {
    let mut items: Vec<ParsedListItem> = Vec::new();
    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(item) = parse_list_item_line(line) {
            items.push(item);
        } else if let Some(last) = items.last_mut() {
            let cont = line.trim();
            if !cont.is_empty() {
                if !last.text.is_empty() {
                    last.text.push(' ');
                }
                last.text.push_str(cont);
            }
        }
    }
    items
}

/// 渲染结构化译文（仅译文模式/导出）：缺失译文的单元回退原文，绝不丢结构。
pub fn render_block_markdown(
    block: &super::ArticleBlock,
    translations: &HashMap<String, String>,
) -> Option<String> {
    render_block_markdown_impl(block, translations, false)
}

/// 双语模式的译文副本：引用块内代码行不重复（原文块已保留代码），避免双语双份代码。
pub fn render_block_markdown_for_bilingual(
    block: &super::ArticleBlock,
    translations: &HashMap<String, String>,
) -> Option<String> {
    render_block_markdown_impl(block, translations, true)
}

fn render_block_markdown_impl(
    block: &super::ArticleBlock,
    translations: &HashMap<String, String>,
    omit_quote_code: bool,
) -> Option<String> {
    use super::BlockKind;
    let lookup = |unit_id: &str, fallback: &str| -> String {
        translations
            .get(unit_id)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| fallback.to_string())
    };
    match block.kind {
        BlockKind::Heading => {
            let unit = block.units.first()?;
            let text = lookup(&unit.id, &unit.source);
            Some(format!(
                "{}{} {}",
                block.indent_prefix,
                "#".repeat(block.heading_level.clamp(1, 6) as usize),
                text
            ))
        }
        BlockKind::Table => render_table_markdown(block, &lookup),
        BlockKind::List => render_list_markdown(block, &lookup),
        BlockKind::Blockquote => render_quote_markdown(block, &lookup, omit_quote_code),
        _ => {
            let unit = block.units.first()?;
            if !unit.translatable {
                return None;
            }
            Some(format!(
                "{}{}",
                block.indent_prefix,
                lookup(&unit.id, &unit.source)
            ))
        }
    }
}

fn escape_table_cell_pipes(cell: &str) -> String {
    let mut out = String::with_capacity(cell.len());
    let mut prev = '\0';
    for ch in cell.chars() {
        if ch == '|' && prev != '\\' {
            out.push('\\');
        }
        out.push(ch);
        prev = ch;
    }
    out
}

fn render_table_markdown(
    block: &super::ArticleBlock,
    lookup: &impl Fn(&str, &str) -> String,
) -> Option<String> {
    let table = block.table.as_ref()?;
    if table.rows.is_empty() {
        return None;
    }
    let mut out = String::new();
    for (rix, row) in table.rows.iter().enumerate() {
        out.push_str(&block.indent_prefix);
        out.push('|');
        for slot in row {
            let cell = match &slot.unit_id {
                Some(uid) => lookup(uid, &slot.text),
                None => slot.text.clone(),
            };
            let cell = escape_table_cell_pipes(&cell.replace('\n', " "));
            out.push(' ');
            out.push_str(&cell);
            out.push_str(" |");
        }
        out.push('\n');
        if rix == 0 {
            out.push_str(&block.indent_prefix);
            out.push('|');
            for ix in 0..row.len() {
                let align = table.align.get(ix).map(String::as_str).unwrap_or("none");
                out.push(' ');
                out.push_str(alignment_marker(align));
                out.push_str(" |");
            }
            out.push('\n');
        }
    }
    Some(out.trim_end_matches('\n').to_string())
}

fn list_item_full_marker(item: &super::ListItemMeta) -> String {
    let mut s = format!("{}{}", item.indent, item.marker);
    if let Some(done) = item.task {
        s.push_str(if done { "[x] " } else { "[ ] " });
    }
    s
}

fn render_list_markdown(
    block: &super::ArticleBlock,
    lookup: &impl Fn(&str, &str) -> String,
) -> Option<String> {
    let list = block.list.as_ref()?;
    if list.items.is_empty() {
        return None;
    }
    let mut out = String::new();
    for item in &list.items {
        let text = match &item.unit_id {
            Some(uid) => lookup(uid, &item.text),
            None => item.text.clone(),
        };
        out.push_str(&list_item_full_marker(item));
        out.push_str(text.trim());
        out.push('\n');
    }
    Some(out.trim_end_matches('\n').to_string())
}

fn render_quote_markdown(
    block: &super::ArticleBlock,
    lookup: &impl Fn(&str, &str) -> String,
    omit_code: bool,
) -> Option<String> {
    let quote = block.quote.as_ref()?;
    if quote.lines.is_empty() {
        return None;
    }
    let mut out = String::new();
    for line in &quote.lines {
        if omit_code && line.code {
            continue;
        }
        out.push_str(&block.indent_prefix);
        out.push_str(&line.prefix);
        let text = if line.code || line.unit_id.is_none() {
            line.text.clone()
        } else {
            let uid = line.unit_id.as_deref().unwrap_or_default();
            lookup(uid, &line.text)
        };
        out.push_str(&text);
        out.push('\n');
    }
    Some(out.trim_end_matches('\n').to_string())
}

/// 仅译文块渲染：返回替换原文块范围的 Markdown（结构化类型；段落/标题仍返回译文文本）。
pub fn render_block_translation_only(
    block: &super::ArticleBlock,
    translations: &HashMap<String, String>,
) -> Option<String> {
    if block.kind == super::BlockKind::Paragraph {
        let unit = block.units.first()?;
        if !unit.translatable {
            return None;
        }
        let text = translations
            .get(&unit.id)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())?;
        return Some(format!("{}{}", block.indent_prefix, text));
    }
    if matches!(
        block.kind,
        super::BlockKind::Table | super::BlockKind::List | super::BlockKind::Blockquote
    ) {
        let any = block.units.iter().any(|u| {
            u.translatable
                && translations
                    .get(&u.id)
                    .is_some_and(|s| !s.trim().is_empty())
        });
        if !any {
            return None;
        }
    }
    render_block_markdown_impl(block, translations, false)
}

// ---------- 行内保护与还原 ----------

const TOK_OPEN: char = '\u{E000}';
const TOK_CLOSE: char = '\u{E001}';

fn make_token(kind: char, idx: usize) -> String {
    format!("{TOK_OPEN}{kind}{idx}{TOK_CLOSE}")
}

fn make_close_token(kind: char, idx: usize) -> String {
    format!("{TOK_OPEN}/{kind}{idx}{TOK_CLOSE}")
}

/// 保护行内结构（粗体/斜体/删除线/链接/行内代码/行内公式/图片）为私用占位符。
///
/// 返回 `(保护后的文本, 还原表)`；还原表为不透明字符串，交给 [`restore_inline_markdown`]。
pub fn protect_inline_markdown(text: &str) -> (String, Vec<String>) {
    let mut saved: Vec<String> = Vec::new();
    let mut out = String::with_capacity(text.len());
    let mut next_idx = 0usize;
    scan_inline(text, &mut out, &mut saved, &mut next_idx);
    (out, saved)
}

fn scan_inline(text: &str, out: &mut String, saved: &mut Vec<String>, next_idx: &mut usize) {
    let mut i = 0usize;
    while i < text.len() {
        let ch = text[i..].chars().next().unwrap();
        // escape pair
        if ch == '\\' && i + 1 < text.len() {
            let next = text[i + 1..].chars().next().unwrap();
            out.push('\\');
            out.push(next);
            i += 1 + next.len_utf8();
            continue;
        }
        // inline code
        if ch == '`' {
            let ticks = text[i..].chars().take_while(|c| *c == '`').count();
            let fence = "`".repeat(ticks);
            if let Some(close_rel) = text[i + ticks..].find(&fence) {
                let end = i + ticks + close_rel + ticks;
                let markdown = text[i..end].to_string();
                let idx = *next_idx;
                *next_idx += 1;
                let tok = make_token('c', idx);
                saved.push(format!("S\u{1}{tok}\u{2}{markdown}"));
                out.push_str(&tok);
                i = end;
                continue;
            }
        }
        // inline math $...$ or \(...\)
        if ch == '$' && !text[i..].starts_with("$$") {
            let rest = &text[i + 1..];
            if let Some(end_rel) = rest.find('$') {
                if end_rel > 0 && !rest[..end_rel].contains('\n') {
                    let end = i + 1 + end_rel + 1;
                    let markdown = text[i..end].to_string();
                    let idx = *next_idx;
                    *next_idx += 1;
                    let tok = make_token('m', idx);
                    saved.push(format!("S\u{1}{tok}\u{2}{markdown}"));
                    out.push_str(&tok);
                    i = end;
                    continue;
                }
            }
        }
        if text[i..].starts_with("\\(") {
            if let Some(rel) = text[i + 2..].find("\\)") {
                let end = i + 2 + rel + 2;
                let markdown = text[i..end].to_string();
                let idx = *next_idx;
                *next_idx += 1;
                let tok = make_token('m', idx);
                saved.push(format!("S\u{1}{tok}\u{2}{markdown}"));
                out.push_str(&tok);
                i = end;
                continue;
            }
        }
        // image ![alt](url)
        if text[i..].starts_with("![") {
            if let Some((end, _close)) = parse_bracket_destination(text, i + 1) {
                let markdown = text[i..end].to_string();
                let idx = *next_idx;
                *next_idx += 1;
                let tok = make_token('i', idx);
                saved.push(format!("S\u{1}{tok}\u{2}{markdown}"));
                out.push_str(&tok);
                i = end;
                continue;
            }
        }
        // inline link [label](dest)
        if ch == '[' {
            if let Some((end, close_bracket)) = parse_bracket_destination(text, i) {
                let label = &text[i + 1..close_bracket];
                let dest_part = text[close_bracket + 1..end].to_string();
                let idx = *next_idx;
                *next_idx += 1;
                let open = make_token('l', idx);
                let close = make_close_token('l', idx);
                let mut inner = String::new();
                scan_inline(label, &mut inner, saved, next_idx);
                saved.push(format!(
                    "W\u{1}{open}\u{2}{close}\u{3}[\u{2}]{dest_part}"
                ));
                out.push_str(&open);
                out.push_str(&inner);
                out.push_str(&close);
                i = end;
                continue;
            }
            // reference link [label][ref]
            if let Some(rest) = text[i..].strip_prefix('[') {
                if let Some(close) = rest.find("][") {
                    if let Some(close2) = rest[close + 2..].find(']') {
                        let end = i + 1 + close + 2 + close2 + 1;
                        let markdown = text[i..end].to_string();
                        let idx = *next_idx;
                        *next_idx += 1;
                        let tok = make_token('i', idx);
                        saved.push(format!("S\u{1}{tok}\u{2}{markdown}"));
                        out.push_str(&tok);
                        i = end;
                        continue;
                    }
                }
            }
        }
        // strikethrough ~~...~~
        if text[i..].starts_with("~~") {
            let after = &text[i + 2..];
            if let Some(rel) = after.find("~~") {
                if rel > 0 && !after[..rel].contains('\n') {
                    let inner_end = i + 2 + rel;
                    let idx = *next_idx;
                    *next_idx += 1;
                    let open = make_token('k', idx);
                    let close = make_close_token('k', idx);
                    let mut inner = String::new();
                    scan_inline(&text[i + 2..inner_end], &mut inner, saved, next_idx);
                    saved.push(format!("W\u{1}{open}\u{2}{close}\u{3}~~\u{2}~~"));
                    out.push_str(&open);
                    out.push_str(&inner);
                    out.push_str(&close);
                    i = inner_end + 2;
                    continue;
                }
            }
        }
        // strong ** / __
        let mut consumed = false;
        for delim in ["**", "__"] {
            if text[i..].starts_with(delim) {
                if let Some(rel) = text[i + 2..].find(delim) {
                    let inner_end = i + 2 + rel;
                    if inner_end > i + 2 {
                        let idx = *next_idx;
                        *next_idx += 1;
                        let open = make_token('s', idx);
                        let close = make_close_token('s', idx);
                        let mut inner = String::new();
                        scan_inline(&text[i + 2..inner_end], &mut inner, saved, next_idx);
                        saved.push(format!(
                            "W\u{1}{open}\u{2}{close}\u{3}{delim}\u{2}{delim}"
                        ));
                        out.push_str(&open);
                        out.push_str(&inner);
                        out.push_str(&close);
                        i = inner_end + 2;
                        consumed = true;
                        break;
                    }
                }
            }
        }
        if consumed {
            continue;
        }
        // emphasis * / _
        for delim in ["*", "_"] {
            if text[i..].starts_with(delim) && !text[i..].starts_with("**") {
                let prev = text[..i].chars().next_back();
                let after = &text[i + 1..];
                let next_ch = after.chars().next();
                if delim == "_"
                    && (prev.is_some_and(|c| c.is_alphanumeric())
                        || next_ch.is_some_and(|c| c.is_alphanumeric()))
                {
                    continue;
                }
                if next_ch.is_some_and(|c| c.is_whitespace() || c == delim.chars().next().unwrap_or('*')) {
                    continue;
                }
                if let Some(rel) = after.find(delim) {
                    let inner_end = i + 1 + rel;
                    if inner_end > i + 1 {
                        let idx = *next_idx;
                        *next_idx += 1;
                        let open = make_token('e', idx);
                        let close = make_close_token('e', idx);
                        let mut inner = String::new();
                        scan_inline(&text[i + 1..inner_end], &mut inner, saved, next_idx);
                        saved.push(format!(
                            "W\u{1}{open}\u{2}{close}\u{3}{delim}\u{2}{delim}"
                        ));
                        out.push_str(&open);
                        out.push_str(&inner);
                        out.push_str(&close);
                        i = inner_end + 1;
                        consumed = true;
                        break;
                    }
                }
            }
        }
        if consumed {
            continue;
        }
        // plain text char (fast path for runs without special chars)
        out.push(ch);
        i += ch.len_utf8();
    }
}

/// 解析 `[label](dest)` 或 `![alt](dest)` 从 `[` 位置开始；返回 `(end_exclusive, close_bracket_index)`。
fn parse_bracket_destination(text: &str, bracket_at: usize) -> Option<(usize, usize)> {
    if text.as_bytes().get(bracket_at) != Some(&b'[') {
        return None;
    }
    let mut depth = 0usize;
    let mut close_bracket = None;
    let mut i = bracket_at;
    while i < text.len() {
        let ch = text[i..].chars().next().unwrap();
        if ch == '\\' && i + 1 < text.len() {
            let next = text[i + 1..].chars().next().unwrap();
            i += 1 + next.len_utf8();
            continue;
        }
        if ch == '[' {
            depth += 1;
        } else if ch == ']' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                close_bracket = Some(i);
                break;
            }
        }
        i += ch.len_utf8();
    }
    let close_bracket = close_bracket?;
    let after = &text[close_bracket + 1..];
    if !after.starts_with('(') {
        return None;
    }
    let mut pdepth = 0usize;
    let mut j = close_bracket + 1;
    while j < text.len() {
        let ch = text[j..].chars().next().unwrap();
        if ch == '\\' && j + 1 < text.len() {
            let next = text[j + 1..].chars().next().unwrap();
            j += 1 + next.len_utf8();
            continue;
        }
        if ch == '(' {
            pdepth += 1;
        } else if ch == ')' {
            pdepth = pdepth.saturating_sub(1);
            if pdepth == 0 {
                return Some((j + 1, close_bracket));
            }
        }
        j += ch.len_utf8();
    }
    None
}

/// 还原行内占位符（不做原文结构校验；调用方通常用 [`restore_inline_markdown_checked`]）。
pub fn restore_inline_markdown(translated: &str, saved: &[String]) -> String {
    if saved.is_empty() {
        return translated.to_string();
    }
    let mut out = String::from(translated);
    // Restore singles and wrappers in saved order (inner entries precede outer wrappers).
    for item in saved {
        if let Some(single) = item.strip_prefix("S\u{1}") {
            if let Some((tok, markdown)) = single.split_once('\u{2}') {
                if let Some(pos) = out.find(tok) {
                    out.replace_range(pos..pos + tok.len(), markdown);
                }
            }
        } else if let Some(wrapper) = item.strip_prefix("W\u{1}") {
            if let Some((open, rest)) = wrapper.split_once('\u{2}') {
                if let Some((close, tail)) = rest.split_once('\u{3}') {
                    if let Some((prefix, suffix)) = tail.split_once('\u{2}') {
                        if let Some(open_pos) = out.find(open) {
                            let after_open = open_pos + open.len();
                            if let Some(close_rel) = out[after_open..].find(close) {
                                let close_pos = after_open + close_rel;
                                let mut replaced =
                                    String::with_capacity(out.len() + prefix.len() + suffix.len());
                                replaced.push_str(&out[..open_pos]);
                                replaced.push_str(prefix);
                                replaced.push_str(&out[after_open..close_pos]);
                                replaced.push_str(suffix);
                                replaced.push_str(&out[close_pos + close.len()..]);
                                out = replaced;
                            }
                        }
                    }
                }
            }
        }
    }
    // Strip residual private-use tokens left by a mangling provider.
    let mut cleaned = String::with_capacity(out.len());
    let mut in_tok = false;
    for ch in out.chars() {
        if ch == TOK_OPEN {
            in_tok = true;
            continue;
        }
        if ch == TOK_CLOSE {
            in_tok = false;
            continue;
        }
        if !in_tok {
            cleaned.push(ch);
        }
    }
    cleaned
}

/// 还原行内占位符并与原文结构签名比对；占位符丢失/错位导致结构损坏时回退原文。
pub fn restore_inline_markdown_checked(
    original: &str,
    translated: &str,
    saved: &[String],
) -> String {
    let restored = restore_inline_markdown(translated, saved);
    if inline_structure_signature(original) == inline_structure_signature(&restored) {
        restored
    } else {
        original.to_string()
    }
}

/// 提取行内结构签名（代码/公式/图片/链接 URL/粗体/斜体/删除线及嵌套顺序），
/// 用于校验还原是否破坏原文结构；保护失败时回退原文而不是输出损坏结构。
pub fn inline_structure_signature(text: &str) -> Vec<String> {
    let mut sig = Vec::new();
    scan_inline_signature(text, &mut sig);
    sig
}

fn scan_inline_signature(text: &str, sig: &mut Vec<String>) {
    let mut i = 0usize;
    while i < text.len() {
        let ch = text[i..].chars().next().unwrap();
        if ch == '\\' && i + 1 < text.len() {
            let next = text[i + 1..].chars().next().unwrap();
            i += 1 + next.len_utf8();
            continue;
        }
        if ch == '`' {
            let ticks = text[i..].chars().take_while(|c| *c == '`').count();
            let fence = "`".repeat(ticks);
            if let Some(rel) = text[i + ticks..].find(&fence) {
                let end = i + ticks + rel + ticks;
                sig.push(format!("code:{}", &text[i + ticks..i + ticks + rel]));
                i = end;
                continue;
            }
        }
        if ch == '$' && !text[i..].starts_with("$$") {
            if let Some(rel) = text[i + 1..].find('$') {
                if rel > 0 && !text[i + 1..i + 1 + rel].contains('\n') {
                    sig.push(format!("math:{}", &text[i + 1..i + 1 + rel]));
                    i = i + 1 + rel + 1;
                    continue;
                }
            }
        }
        if text[i..].starts_with("\\(") {
            if let Some(rel) = text[i + 2..].find("\\)") {
                let end = i + 2 + rel + 2;
                sig.push(format!("math:{}", &text[i + 2..i + 2 + rel]));
                i = end;
                continue;
            }
        }
        if text[i..].starts_with("![") {
            if let Some((end, close)) = parse_bracket_destination(text, i + 1) {
                sig.push(format!("image:{}", &text[close + 1..end]));
                i = end;
                continue;
            }
        }
        if ch == '[' {
            if let Some((end, close)) = parse_bracket_destination(text, i) {
                let label = &text[i + 1..close];
                let mut inner = Vec::new();
                scan_inline_signature(label, &mut inner);
                sig.push(format!("link:{}:{inner:?}", &text[close + 1..end]));
                i = end;
                continue;
            }
        }
        if text[i..].starts_with("~~") {
            let after = &text[i + 2..];
            if let Some(rel) = after.find("~~") {
                if rel > 0 && !after[..rel].contains('\n') {
                    let inner_end = i + 2 + rel;
                    let mut inner = Vec::new();
                    scan_inline_signature(&text[i + 2..inner_end], &mut inner);
                    sig.push(format!("strike:{inner:?}"));
                    i = inner_end + 2;
                    continue;
                }
            }
        }
        let mut consumed = false;
        for delim in ["**", "__"] {
            if text[i..].starts_with(delim) {
                if let Some(rel) = text[i + 2..].find(delim) {
                    let inner_end = i + 2 + rel;
                    if inner_end > i + 2 {
                        let mut inner = Vec::new();
                        scan_inline_signature(&text[i + 2..inner_end], &mut inner);
                        sig.push(format!("strong:{inner:?}"));
                        i = inner_end + 2;
                        consumed = true;
                        break;
                    }
                }
            }
        }
        if consumed {
            continue;
        }
        for delim in ["*", "_"] {
            if text[i..].starts_with(delim) && !text[i..].starts_with("**") {
                let prev = text[..i].chars().next_back();
                let after = &text[i + 1..];
                let next_ch = after.chars().next();
                if delim == "_"
                    && (prev.is_some_and(|c| c.is_alphanumeric())
                        || next_ch.is_some_and(|c| c.is_alphanumeric()))
                {
                    continue;
                }
                if next_ch.is_some_and(|c| c.is_whitespace() || c == delim.chars().next().unwrap_or('*')) {
                    continue;
                }
                if let Some(rel) = after.find(delim) {
                    let inner_end = i + 1 + rel;
                    if inner_end > i + 1 {
                        let mut inner = Vec::new();
                        scan_inline_signature(&text[i + 1..inner_end], &mut inner);
                        sig.push(format!("emphasis:{inner:?}"));
                        i = inner_end + 1;
                        consumed = true;
                        break;
                    }
                }
            }
        }
        if consumed {
            continue;
        }
        i += ch.len_utf8();
    }
}

/// 把超长文本按段落/句子/空白分片到 `max_chars` 内（保留原顺序）。
pub fn split_text_chunks(text: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(80);
    if text.chars().count() <= max_chars {
        return vec![text.to_string()];
    }
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_len = 0usize;
    let mut pieces: Vec<&str> = Vec::new();
    let mut start = 0usize;
    for (idx, ch) in text.char_indices() {
        if matches!(
            ch,
            '\n' | '。' | '！' | '？' | '.' | '!' | '?' | ';' | '；'
        ) {
            let end = idx + ch.len_utf8();
            pieces.push(&text[start..end]);
            start = end;
        }
    }
    if start < text.len() {
        pieces.push(&text[start..]);
    }
    for piece in pieces {
        let plen = piece.chars().count();
        if current_len > 0 && current_len + plen > max_chars {
            chunks.push(current.trim().to_string());
            current.clear();
            current_len = 0;
        }
        if plen > max_chars {
            for word in piece.split_inclusive(char::is_whitespace) {
                let wlen = word.chars().count();
                if current_len > 0 && current_len + wlen > max_chars {
                    chunks.push(current.trim().to_string());
                    current.clear();
                    current_len = 0;
                }
                current.push_str(word);
                current_len += wlen;
            }
        } else {
            current.push_str(piece);
            current_len += plen;
        }
    }
    if !current.trim().is_empty() {
        chunks.push(current.trim().to_string());
    }
    if chunks.is_empty() {
        vec![text.to_string()]
    } else {
        chunks
    }
}
