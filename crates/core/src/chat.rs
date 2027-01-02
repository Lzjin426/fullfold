//! AI 对话结构化归档（ChatGPT / Claude / Gemini / DeepSeek / 豆包 / Kimi / Grok / Perplexity / Qwen）。
//!
//! - 数据真相源：条目 `item.json` 的 `chat` 字段（轮次/角色/块类型/图片 Prompt）；
//! - Markdown 由本模块按稳定规则渲染，同对话续存时旧轮次逐字一致，划词高亮与批注锚点可原样保留；
//! - 本模块严禁依赖 GPUI/界面，wasm 照常编译。

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

/// 单场对话最大轮次数（防止异常载荷撑爆索引/渲染）。
pub const MAX_CHAT_ROUNDS: usize = 500;
/// 单场对话最大块数。
pub const MAX_CHAT_BLOCKS: usize = 20_000;
/// 单个文本块最大字符数。
pub const MAX_CHAT_TEXT_CHARS: usize = 400_000;

/// 对话内结构化块类型（与扩展 `ChatBlockKind` 一一对应）。
pub const CHAT_BLOCK_KINDS: [&str; 8] = [
    "paragraph",
    "code",
    "formula",
    "table",
    "quote",
    "source",
    "thinking",
    "image",
];

/// 保存范围。
pub const CHAT_SCOPES: [&str; 5] = ["whole", "selected", "round", "answer", "clip"];

/// 回答内的单个结构化块。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChatBlock {
    /// 块类型：paragraph / code / formula / table / quote / source / thinking / image。
    pub kind: String,
    /// 文本内容；image 块为空串。
    #[serde(default)]
    pub text: String,
    /// 代码块语言标识（如 rust / python）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    /// 思考过程默认折叠标记。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collapsed: Option<bool>,
    /// 图片原始地址。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// 图片本地落盘相对路径（如 `files/inline/xxxx.png`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
    /// AI 生成提示词（Prompt）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// 图片替代文本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
    /// 图片显示宽（像素，页面声明或实测）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// 图片显示高（像素）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// 来源链接标题。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// 一轮问答（用户提问 + AI 回答块）。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChatRound {
    /// 全局轮次序号（0 起，同对话内稳定）。
    pub index: u32,
    /// 用户提问。
    #[serde(default)]
    pub question: String,
    /// AI 回答结构化块。
    #[serde(default)]
    pub answer: Vec<ChatBlock>,
}

/// 单场 AI 对话归档（`item.json` 的 `chat` 字段）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatArchive {
    /// 站点标识：chatgpt / deepseek / claude / gemini / doubao / kimi / grok / perplexity / qwen。
    pub platform: String,
    /// 站点显示名。
    #[serde(default)]
    pub platform_label: String,
    /// 页面可见模型名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// 对话标题。
    #[serde(default)]
    pub title: String,
    /// 规范化对话原链接（同对话续存匹配键）。
    pub source_url: String,
    /// 保存范围：whole / selected / round / answer / clip。
    #[serde(default = "default_scope")]
    pub scope: String,
    /// 轮次列表。
    #[serde(default)]
    pub rounds: Vec<ChatRound>,
    /// `clip` 范围下的选中片段文本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<String>,
    /// 首次捕获时间（ISO8601）。
    #[serde(default)]
    pub captured_at: String,
    /// 最近一次写入时间（ISO8601）。
    #[serde(default)]
    pub updated_at: String,
}

/// 清洗对话归档内全部结构化文本字段（提问、回答块 text/url/prompt/alt/title 等），
/// 保留本地图片路径与合法内容；供首存、续存与导出公开投影统一调用。
#[cfg(not(target_family = "wasm"))]
pub fn scrub_chat_archive(archive: &mut ChatArchive) {
    let clean = crate::article::scrub_share_token_urls_in_text;
    let clean_opt = |value: &mut Option<String>| {
        if let Some(text) = value.as_mut() {
            *text = clean(text);
        }
    };
    archive.platform = clean(&archive.platform);
    archive.platform_label = clean(&archive.platform_label);
    clean_opt(&mut archive.model);
    archive.title = clean(&archive.title);
    archive.source_url = crate::article::scrub_share_token_url(&archive.source_url);
    archive.scope = clean(&archive.scope);
    clean_opt(&mut archive.clip);
    archive.captured_at = clean(&archive.captured_at);
    archive.updated_at = clean(&archive.updated_at);
    for round in &mut archive.rounds {
        round.question = clean(&round.question);
        for block in &mut round.answer {
            block.kind = clean(&block.kind);
            block.text = clean(&block.text);
            clean_opt(&mut block.lang);
            clean_opt(&mut block.url);
            clean_opt(&mut block.local_path);
            clean_opt(&mut block.prompt);
            clean_opt(&mut block.alt);
            clean_opt(&mut block.title);
        }
    }
}

fn default_scope() -> String {
    "whole".to_string()
}

/// AI 对话 URL 规范化：去掉查询串、片段与尾斜杠，同一对话的续存匹配键唯一。
///
/// 例外：x.com 的 Grok 会话标识在查询串 `?conversation=<id>`（或路径 `/i/grok/<id>`），
/// 必须保留会话 ID，否则不同会话会被归一成同一地址而互相吞并。与扩展
/// `extension/src/lib/aiChat/sites.ts` 的 `normalizeUrl` 保持同口径。
#[cfg(not(target_family = "wasm"))]
pub fn normalize_source_url(raw: &str) -> String {
    let value = raw.trim();
    if value.is_empty() {
        return String::new();
    }
    match url::Url::parse(value) {
        Ok(url) => {
            let host = url.host_str().unwrap_or("").to_ascii_lowercase();
            let path = url.path();
            if matches!(host.as_str(), "x.com" | "www.x.com" | "twitter.com" | "www.twitter.com")
                && (path == "/i/grok" || path.starts_with("/i/grok/"))
            {
                let segment = path.strip_prefix("/i/grok/").unwrap_or("").trim_matches('/');
                let conversation = if !segment.is_empty() {
                    Some(segment.to_string())
                } else {
                    url.query_pairs()
                        .find(|(key, _)| key == "conversation")
                        .map(|(_, value)| value.trim().to_string())
                        .filter(|value| !value.is_empty())
                };
                let host_port = match url.port() {
                    Some(port) => format!("{}:{}", url.host_str().unwrap_or("x.com"), port),
                    None => url.host_str().unwrap_or("x.com").to_string(),
                };
                return match conversation {
                    Some(id) => format!("{}://{}/i/grok/{}", url.scheme(), host_port, id),
                    None => format!("{}://{}/i/grok", url.scheme(), host_port),
                };
            }
            let mut normalized = url;
            normalized.set_query(None);
            normalized.set_fragment(None);
            let mut text = normalized.to_string();
            while text.ends_with('/') {
                text.pop();
            }
            text
        }
        Err(_) => value.trim_end_matches('/').to_string(),
    }
}

/// wasm 演示构建的轻量同口径 URL 规范化（不引入系统网络栈；桌面原生路径用 `url` crate）。
#[cfg(target_family = "wasm")]
pub fn normalize_source_url(raw: &str) -> String {
    let value = raw.trim();
    if value.is_empty() {
        return String::new();
    }
    let Some((scheme, rest)) = value.split_once("://") else {
        return value.trim_end_matches('/').to_string();
    };
    let rest = rest.split('#').next().unwrap_or(rest);
    let (before_q, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (authority, path) = match before_q.split_once('/') {
        Some((a, p)) => (a, format!("/{p}")),
        None => (before_q, String::new()),
    };
    let host = authority.to_ascii_lowercase();
    let path_trim = path.trim_end_matches('/');
    if matches!(host.as_str(), "x.com" | "www.x.com" | "twitter.com" | "www.twitter.com")
        && (path_trim == "/i/grok" || path_trim.starts_with("/i/grok/"))
    {
        let segment = path_trim.strip_prefix("/i/grok/").unwrap_or("").trim_matches('/');
        let conversation = if !segment.is_empty() {
            Some(segment.to_string())
        } else {
            query
                .split('&')
                .find_map(|pair| {
                    let (k, v) = pair.split_once('=')?;
                    (k == "conversation").then(|| v.trim().to_string())
                })
                .filter(|v| !v.is_empty())
        };
        let scheme = scheme.to_ascii_lowercase();
        return match conversation {
            Some(id) => format!("{scheme}://{authority}/i/grok/{id}"),
            None => format!("{scheme}://{authority}/i/grok"),
        };
    }
    let mut out = format!("{}://{}{}", scheme.to_ascii_lowercase(), authority, path);
    while out.ends_with('/') {
        out.pop();
    }
    out
}

impl ChatArchive {
    /// 载荷结构校验：站点/范围/块类型合法且规模在上限内。
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.platform.trim().is_empty() || self.platform.len() > 32 {
            return Err("bad_chat_platform");
        }
        if !CHAT_SCOPES.contains(&self.scope.as_str()) {
            return Err("bad_chat_scope");
        }
        if self.source_url.trim().is_empty() || self.source_url.len() > 4096 {
            return Err("bad_chat_source_url");
        }
        if self.title.chars().count() > 1000 || self.platform_label.chars().count() > 64 {
            return Err("chat_metadata_too_long");
        }
        if self.rounds.len() > MAX_CHAT_ROUNDS {
            return Err("too_many_chat_rounds");
        }
        let mut blocks = 0usize;
        for round in &self.rounds {
            if round.question.chars().count() > MAX_CHAT_TEXT_CHARS {
                return Err("chat_text_too_long");
            }
            blocks += round.answer.len();
            if blocks > MAX_CHAT_BLOCKS {
                return Err("too_many_chat_blocks");
            }
            for block in &round.answer {
                if !CHAT_BLOCK_KINDS.contains(&block.kind.as_str()) {
                    return Err("bad_chat_block_kind");
                }
                if block.text.chars().count() > MAX_CHAT_TEXT_CHARS {
                    return Err("chat_text_too_long");
                }
                if block.kind == "image" {
                    let url = block.url.as_deref().unwrap_or("").trim();
                    let local = block.local_path.as_deref().unwrap_or("").trim();
                    if url.is_empty() && local.is_empty() {
                        return Err("chat_image_missing_source");
                    }
                }
            }
        }
        Ok(())
    }

    /// 对话全部图片（按 URL 去重，保留首个 Prompt）。
    pub fn images(&self) -> Vec<ChatImageRef<'_>> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for round in &self.rounds {
            for block in &round.answer {
                if block.kind != "image" {
                    continue;
                }
                let Some(url) = block.url.as_deref().filter(|u| !u.trim().is_empty()) else {
                    continue;
                };
                if !seen.insert(url.to_string()) {
                    continue;
                }
                out.push(ChatImageRef {
                    url,
                    prompt: block.prompt.as_deref(),
                });
            }
        }
        out
    }
}

/// 对话图片引用（供测试/上层读取）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatImageRef<'a> {
    /// 图片原始 URL。
    pub url: &'a str,
    /// 对应生成提示词（Prompt）。
    pub prompt: Option<&'a str>,
}

/// 思考块折叠摘要文案（与扩展 `render.ts` 一致）。
pub const THINKING_SUMMARY: &str = "思考过程 · 点击展开";

fn render_quote(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            let stripped = line.trim_start().strip_prefix('>').map(str::trim_start).unwrap_or(line);
            format!("> {stripped}").trim_end().to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 按与扩展 `renderChatBlock` 相同规则渲染单个块。
pub fn render_block(block: &ChatBlock) -> String {
    match block.kind.as_str() {
        "paragraph" => block.text.trim().to_string(),
        "code" => {
            let lang = block.lang.as_deref().unwrap_or("");
            format!("```{lang}\n{}\n```", block.text.trim_end_matches('\n'))
        }
        "formula" => format!("$$\n{}\n$$", block.text.trim()),
        "table" => block.text.trim().to_string(),
        "quote" => render_quote(block.text.trim()),
        "source" => {
            if let Some(url) = block.url.as_deref().filter(|u| !u.trim().is_empty()) {
                let title = block
                    .title
                    .as_deref()
                    .filter(|t| !t.trim().is_empty())
                    .or_else(|| (!block.text.trim().is_empty()).then_some(block.text.as_str()))
                    .unwrap_or(url);
                format!("- [{title}]({url})")
            } else {
                format!("- {}", block.text.trim())
            }
        }
        "thinking" => format!(
            "<details>\n<summary>{THINKING_SUMMARY}</summary>\n\n{}\n\n</details>",
            block.text.trim()
        ),
        "image" => {
            let target = block
                .local_path
                .as_deref()
                .filter(|p| !p.trim().is_empty())
                .or_else(|| block.url.as_deref())
                .unwrap_or("");
            if target.trim().is_empty() {
                return String::new();
            }
            let image = format!("![{}]({})", block.alt.as_deref().unwrap_or(""), target.trim());
            match block.prompt.as_deref().filter(|p| !p.trim().is_empty()) {
                Some(prompt) => format!("{image}\n\n{}", render_quote(&format!("生成 Prompt：{}", prompt.trim()))),
                None => image,
            }
        }
        _ => String::new(),
    }
}

fn render_round(round: &ChatRound) -> String {
    let mut parts: Vec<String> = vec![format!("## 第 {} 轮", round.index + 1)];
    let question = round.question.trim();
    if !question.is_empty() {
        parts.push("**我的提问**".to_string());
        parts.push(question.to_string());
    }
    let blocks: Vec<String> = round
        .answer
        .iter()
        .map(render_block)
        .filter(|part| !part.trim().is_empty())
        .collect();
    if !blocks.is_empty() {
        if !question.is_empty() {
            parts.push("**AI 回答**".to_string());
        }
        parts.push(blocks.join("\n\n"));
    }
    parts.join("\n\n")
}

/// 渲染归档为稳定 Markdown（与扩展 `renderChatMarkdown` 逐字一致）。
pub fn render_markdown(archive: &ChatArchive) -> String {
    let title = if archive.title.trim().is_empty() {
        "AI 对话"
    } else {
        archive.title.trim()
    };
    let mut parts: Vec<String> = vec![format!("# {title}")];
    if archive.scope == "clip" {
        let clip = archive
            .clip
            .as_deref()
            .filter(|c| !c.trim().is_empty())
            .or_else(|| archive.rounds.first().and_then(|r| r.answer.first()).map(|b| b.text.as_str()))
            .unwrap_or("");
        if !clip.trim().is_empty() {
            parts.push(render_quote(clip.trim()));
        }
        return parts.join("\n\n");
    }
    for round in &archive.rounds {
        parts.push(render_round(round));
    }
    parts.join("\n\n")
}

/// 归档纯文本（搜索/摘要用）。
pub fn plain_text(archive: &ChatArchive) -> String {
    if archive.scope == "clip" {
        let clip = archive
            .clip
            .as_deref()
            .filter(|c| !c.trim().is_empty())
            .or_else(|| archive.rounds.first().and_then(|r| r.answer.first()).map(|b| b.text.as_str()))
            .unwrap_or("");
        return clip.trim().to_string();
    }
    let mut chunks: Vec<String> = Vec::new();
    for round in &archive.rounds {
        if !round.question.trim().is_empty() {
            chunks.push(round.question.trim().to_string());
        }
        for block in &round.answer {
            if block.kind == "image" {
                if let Some(alt) = block.alt.as_deref().filter(|a| !a.trim().is_empty()) {
                    chunks.push(alt.trim().to_string());
                }
                if let Some(prompt) = block.prompt.as_deref().filter(|p| !p.trim().is_empty()) {
                    chunks.push(format!("生成 Prompt：{}", prompt.trim()));
                }
            } else if !block.text.trim().is_empty() {
                chunks.push(block.text.trim().to_string());
            }
        }
    }
    chunks.join("\n\n")
}

/// 把图片映射（原始 URL → 本地相对路径）回填到单个轮次的回答图片块与提问内联图片引用。
pub(crate) fn apply_image_mapping_to_round(
    round: &mut ChatRound,
    mapping: &HashMap<String, String>,
    dropped: &HashSet<String>,
) {
    let rewrite_question = |question: &str| -> String {
        rewrite_question_images(question, |alt, target| {
            let target = target.trim();
            if let Some(local) = mapping.get(target) {
                return Some(format!("![{alt}]({local})"));
            }
            if dropped.contains(target) {
                // 去掉被拒占位图留下的空图引用。
                return Some(String::new());
            }
            None
        })
        .trim()
        .to_string()
    };
    round.question = rewrite_question(&round.question);
    // 被拒的透明占位图直接移除图片块，避免留下一张无本地文件的空图。
    round.answer.retain(|block| {
        !(block.kind == "image"
            && block
                .url
                .as_deref()
                .map(str::trim)
                .is_some_and(|url| dropped.contains(url)))
    });
    for block in &mut round.answer {
        if block.kind != "image" {
            continue;
        }
        if let Some(url) = block.url.as_deref() {
            if let Some(local) = mapping.get(url.trim()) {
                block.local_path = Some(local.clone());
            } else if dropped.contains(url.trim()) {
                block.local_path = None;
            }
        }
    }
}

/// 把图片映射（原始 URL → 本地相对路径）回填到对话归档与提问内联图片引用。
pub fn apply_image_mapping(
    archive: &mut ChatArchive,
    mapping: &HashMap<String, String>,
    dropped: &HashSet<String>,
) {
    for round in &mut archive.rounds {
        apply_image_mapping_to_round(round, mapping, dropped);
    }
}

/// 同对话续存合并：旧轮次原样保留（保护划词高亮/批注锚点），只追加新轮次或补全流式半截。
///
/// 规则：
/// - 同 `index` 且提问相同（或一方为空）时：
///   - 旧回答为空、或旧回答是本次回答的「流式前缀」（块数不多、前块一致、尾块文本为前缀）→ 用本次覆盖，
///     保留旧图片本地路径与旧提问中的本地配图引用；
///   - 旧回答已完成且与本次不同（用户重新生成）→ 保留旧内容，不静默覆盖；
/// - 同 `index` 但提问不同（长对话虚拟化窗口滑动造成 index 撞车）→ 若已有同提问轮次则视为重复跳过，
///   否则分配新 index 追加，绝不丢新轮次；
/// - 未出现的 `index` → 追加；同提问已存在于其它 index → 仅允许前缀补全，不重复追加。
///
/// 提问内图片是提问身份的一部分：两个轮次文字相同但图片不同（或无法证明本地图与远端图对应）时
/// 视为不同提问，绝不互相覆盖或静默吞并。纯函数版没有图片对应表，只按图片目标字面相等匹配；
/// 需要把本地 `files/inline/…` 与远端/重试图片对应的调用方使用
/// [`merge_rounds_with_question_images`] 传入可靠对应表。
///
/// 返回 `(合并后的归档, 新增或更新的轮次数)`。
pub fn merge_rounds(old: &ChatArchive, incoming: &ChatArchive) -> (ChatArchive, usize) {
    merge_rounds_with_question_images(old, incoming, &HashMap::new())
}

/// 带提问图片可靠对应表的同对话续存合并。
///
/// `question_image_aliases` 只允许放入有可靠依据的映射（同 URL 已有本地路径、或本次已解析图片的
/// 内容寻址本地路径）；映射到同一本地路径的本地/远端图片才被视为同一张图。缺映射或映射冲突时
/// 按不同图片处理，保留两轮。
pub fn merge_rounds_with_question_images(
    old: &ChatArchive,
    incoming: &ChatArchive,
    question_image_aliases: &HashMap<String, String>,
) -> (ChatArchive, usize) {
    let mut merged = old.clone();
    merged.scope = "whole".to_string();
    if !incoming.title.trim().is_empty() {
        merged.title = incoming.title.clone();
    }
    if incoming
        .model
        .as_deref()
        .map(str::trim)
        .is_some_and(|m| !m.is_empty())
    {
        merged.model = incoming.model.clone();
    }
    if !incoming.platform_label.trim().is_empty() {
        merged.platform_label = incoming.platform_label.clone();
    }
    if merged.captured_at.trim().is_empty() {
        merged.captured_at = incoming.captured_at.clone();
    }
    if !incoming.updated_at.trim().is_empty() {
        merged.updated_at = incoming.updated_at.clone();
    }
    let normalize = |question: &str| normalize_question_with(question, question_image_aliases);
    let mut changed = 0usize;
    let mut next_index = merged
        .rounds
        .iter()
        .map(|round| round.index)
        .max()
        .map_or(0, |max| max.saturating_add(1));

    for round in &incoming.rounds {
        let new_question = normalize(&round.question);
        if let Some(existing_ix) = merged.rounds.iter().position(|r| r.index == round.index) {
            let existing = &merged.rounds[existing_ix];
            let old_question = normalize(&existing.question);
            let question_compatible =
                old_question.is_empty() || new_question.is_empty() || old_question == new_question;
            if question_compatible {
                if enum_round_update(existing, round) {
                    let adopted = adopt_incoming(existing, round, question_image_aliases);
                    merged.rounds[existing_ix] = adopted;
                    changed += 1;
                }
                continue;
            }
            // index 撞车但提问不同（含同文字不同图片）：虚拟化窗口滑动等；优先按完整提问身份去重，
            // 否则分配新 index 追加，绝不丢新轮次。
            if !new_question.is_empty()
                && let Some(dup_ix) = merged
                    .rounds
                    .iter()
                    .position(|r| normalize(&r.question) == new_question)
            {
                let existing = &merged.rounds[dup_ix];
                if enum_round_update(existing, round) {
                    let adopted = adopt_incoming(existing, round, question_image_aliases);
                    merged.rounds[dup_ix] = adopted;
                    changed += 1;
                }
                continue;
            }
            let mut remapped = round.clone();
            remapped.index = next_index;
            next_index = next_index.saturating_add(1);
            merged.rounds.push(remapped);
            changed += 1;
            continue;
        }
        // 未按 index 命中：先看同提问是否已存在（例如虚拟化窗口重新编号）。
        if !new_question.is_empty()
            && let Some(dup_ix) = merged
                .rounds
                .iter()
                .position(|r| normalize(&r.question) == new_question)
        {
            let existing = &merged.rounds[dup_ix];
            if enum_round_update(existing, round) {
                let adopted = adopt_incoming(existing, round, question_image_aliases);
                merged.rounds[dup_ix] = adopted;
                changed += 1;
            }
            continue;
        }
        merged.rounds.push(round.clone());
        next_index = next_index.max(round.index.saturating_add(1));
        changed += 1;
    }
    merged.rounds.sort_by_key(|round| round.index);
    (merged, changed)
}

fn normalize_question_with(question: &str, aliases: &HashMap<String, String>) -> String {
    rewrite_question_images(question, |alt, target| {
        let identity = aliases.get(target).map(String::as_str).unwrap_or(target);
        Some(format!("![{alt}]({identity})"))
    })
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
}

/// 解析从 `start` 开始的 Markdown 图片 `![alt](target)`，返回 `(alt, target, 结束字节位置)`。
///
/// `target` 支持成对括号（如 `https://…/ref(1).png`）；允许目标后有空白分隔的标题但只取目标本身。
/// 解析失败（缺少 `]`/`(`/闭合 `)`）返回 `None`，调用方按普通文本原样保留。
fn parse_question_image(input: &str, start: usize) -> Option<(&str, &str, usize)> {
    let bytes = input.as_bytes();
    if start >= bytes.len() || !input[start..].starts_with("![") {
        return None;
    }
    let alt_start = start + 2;
    let mut i = alt_start;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b']' => break,
            _ => i += 1,
        }
    }
    if i >= bytes.len() || bytes[i] != b']' {
        return None;
    }
    let alt = &input[alt_start..i];
    i += 1;
    if i >= bytes.len() || bytes[i] != b'(' {
        return None;
    }
    i += 1;
    let target_start = i;
    let mut depth = 0usize;
    let mut target_end: Option<usize> = None;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                if depth == 0 {
                    let end = target_end.unwrap_or(i);
                    return Some((alt, input[target_start..end].trim(), i + 1));
                }
                depth -= 1;
                i += 1;
            }
            b' ' | b'\t' | b'\r' | b'\n' if depth == 0 => {
                if target_end.is_none() {
                    target_end = Some(i);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

/// 按 Markdown 图片语法重写提问中的图片 token；`rewrite` 返回 `None` 时原样保留该 token。
/// 图片之外的文字（标题、普通链接、公式等）逐字保留。
pub fn rewrite_question_images(
    input: &str,
    mut rewrite: impl FnMut(&str, &str) -> Option<String>,
) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while let Some(rel) = input[cursor..].find("![") {
        let start = cursor + rel;
        if let Some((alt, target, end)) = parse_question_image(input, start) {
            out.push_str(&input[cursor..start]);
            match rewrite(alt, target) {
                Some(replacement) => out.push_str(&replacement),
                None => out.push_str(&input[start..end]),
            }
            cursor = end;
        } else {
            let next = start + 2;
            out.push_str(&input[cursor..next]);
            cursor = next;
        }
    }
    out.push_str(&input[cursor..]);
    out
}

/// 提取提问内的 Markdown 图片目标（保持出现顺序；URL 含成对括号时完整保留）。
pub fn question_image_targets(question: &str) -> Vec<String> {
    let mut targets = Vec::new();
    rewrite_question_images(question, |_alt, target| {
        targets.push(target.trim().to_string());
        None
    });
    targets
}

/// 旧回答是否可被本次回答覆盖：旧为空、或旧是本次的流式前缀（含逐字相同的完整回答）。
fn enum_round_update(existing: &ChatRound, incoming: &ChatRound) -> bool {
    if existing.answer.is_empty() {
        // 旧回答为空：本次回答为空时，仅当本次补上了提问才需要更新。
        return !incoming.answer.is_empty()
            || (existing.question.trim().is_empty() && !incoming.question.trim().is_empty());
    }
    if incoming.answer.is_empty() {
        return false;
    }
    let Some(offset) = streaming_prefix_offset(&existing.answer, &incoming.answer) else {
        return false;
    };
    if offset > 0 {
        // 本次在正文前补上了先前未出现的思考块（例如流式早期思考块尚未渲染）。
        return true;
    }
    // 旧块均与本次一致；若本次更长，或尾块文本继续增长，或旧提问为空而本次带上提问，则需要更新。
    incoming.answer.len() > existing.answer.len()
        || incoming
            .answer
            .iter()
            .zip(existing.answer.iter())
            .any(|(new, old)| new.text != old.text)
        || (existing.question.trim().is_empty() && !incoming.question.trim().is_empty())
}

/// 旧回答若可作为本次回答的流式前缀，返回本次回答中对应起点的块偏移。
///
/// 先尝试从 0 对齐；若旧回答没有思考块而本次回答先出现了若干个 `thinking` 块
/// （流式早期思考块尚未渲染、完成时才补上），允许跳过本次开头的思考块再对齐。
fn streaming_prefix_offset(existing: &[ChatBlock], incoming: &[ChatBlock]) -> Option<usize> {
    if blocks_are_prefix_of(existing, incoming) {
        return Some(0);
    }
    if existing.first().is_some_and(|block| block.kind == "thinking") {
        return None;
    }
    let leading_thinking = incoming
        .iter()
        .take_while(|block| block.kind == "thinking")
        .count();
    if leading_thinking > 0 && blocks_are_prefix_of(existing, &incoming[leading_thinking..]) {
        return Some(leading_thinking);
    }
    None
}

/// `existing` 是否为 `incoming` 的流式前缀（忽略核心回填的 `local_path` 与尺寸）。
fn blocks_are_prefix_of(existing: &[ChatBlock], incoming: &[ChatBlock]) -> bool {
    if existing.len() > incoming.len() {
        return false;
    }
    for (old, new) in existing.iter().zip(incoming.iter()) {
        if old.kind != new.kind
            || old.lang != new.lang
            || old.collapsed != new.collapsed
            || old.url != new.url
            || old.prompt != new.prompt
            || old.alt != new.alt
            || old.title != new.title
        {
            return false;
        }
        // 任意旧块都可能处于流式半截（文本持续增长）：只要旧文本是本次对应块的前缀即可；
        // 已完成但内容不同的重新生成不会以前缀关系命中，因而保留旧回答。
        if !new.text.starts_with(old.text.as_str()) {
            return false;
        }
    }
    true
}

/// 采用本次轮次内容，但保留旧轮次图片本地路径与已本地化的提问配图引用。
fn adopt_incoming(
    existing: &ChatRound,
    incoming: &ChatRound,
    question_image_aliases: &HashMap<String, String>,
) -> ChatRound {
    let mut next = incoming.clone();
    // 采用内容时仍落在旧轮次既有槽位：虚拟化重新编号后通过提问身份命中其它 index 时，
    // 不得沿用 incoming.index 造成索引重复或旧轮次漂移。
    next.index = existing.index;
    let old_question = normalize_question_with(&existing.question, question_image_aliases);
    if !old_question.is_empty()
        && old_question == normalize_question_with(&incoming.question, question_image_aliases)
    {
        next.question = existing.question.clone();
    } else if !existing.question.trim().is_empty() && incoming.question.trim().is_empty() {
        next.question = existing.question.clone();
    }
    for block in next.answer.iter_mut() {
        if block.kind == "image" && block.local_path.is_none() {
            if let Some(old) = existing
                .answer
                .iter()
                .find(|old| old.kind == "image" && old.url == block.url)
            {
                block.local_path = old.local_path.clone();
            }
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_archive(extra_round: Option<u32>) -> ChatArchive {
        let mut rounds = vec![
            ChatRound {
                index: 0,
                question: "画一座海边拱廊。".to_string(),
                answer: vec![
                    ChatBlock {
                        kind: "thinking".to_string(),
                        text: "先确定海平线。".to_string(),
                        collapsed: Some(true),
                        ..Default::default()
                    },
                    ChatBlock {
                        kind: "paragraph".to_string(),
                        text: "太阳高度角为 $L = h / \\tan \\alpha$。".to_string(),
                        ..Default::default()
                    },
                    ChatBlock {
                        kind: "image".to_string(),
                        url: Some("https://images.example.test/chat/arcade.png".to_string()),
                        alt: Some("海边拱廊".to_string()),
                        prompt: Some("暖砂岩拱廊，低机位".to_string()),
                        ..Default::default()
                    },
                ],
            },
            ChatRound {
                index: 1,
                question: "用 Python 举例。".to_string(),
                answer: vec![
                    ChatBlock {
                        kind: "code".to_string(),
                        text: "print(1)".to_string(),
                        lang: Some("python".to_string()),
                        ..Default::default()
                    },
                    ChatBlock {
                        kind: "formula".to_string(),
                        text: "L = \\frac{h}{\\tan\\alpha}".to_string(),
                        ..Default::default()
                    },
                    ChatBlock {
                        kind: "table".to_string(),
                        text: "| 时间 | 光线 |\n| --- | --- |\n| 黄昏 | 暖逆光 |".to_string(),
                        ..Default::default()
                    },
                ],
            },
        ];
        if let Some(index) = extra_round {
            rounds.push(ChatRound {
                index,
                question: "用 Rust 写一个函数。".to_string(),
                answer: vec![ChatBlock {
                    kind: "code".to_string(),
                    text: "fn shadow_len() {}".to_string(),
                    lang: Some("rust".to_string()),
                    ..Default::default()
                }],
            });
        }
        ChatArchive {
            platform: "deepseek".to_string(),
            platform_label: "DeepSeek".to_string(),
            model: Some("DeepSeek V3".to_string()),
            title: "海岸拱廊的光影与构图".to_string(),
            source_url: "https://chat.deepseek.com/a/chat/s/abc".to_string(),
            scope: "whole".to_string(),
            rounds,
            clip: None,
            captured_at: "2026-12-25T13:00:00.000Z".to_string(),
            updated_at: "2026-12-25T13:00:00.000Z".to_string(),
        }
    }

    #[test]
    fn archive_json_round_trips_and_validates() {
        let archive = sample_archive(Some(2));
        let raw = serde_json::to_string(&archive).unwrap();
        let back: ChatArchive = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, archive);
        assert!(archive.validate().is_ok());
        let images = archive.images();
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].prompt, Some("暖砂岩拱廊，低机位"));
    }

    #[test]
    fn rejects_unknown_block_kind_and_oversized_rounds() {
        let mut bad = sample_archive(None);
        bad.rounds[0].answer[0].kind = "bogus".to_string();
        assert_eq!(bad.validate().unwrap_err(), "bad_chat_block_kind");
        let mut huge = sample_archive(None);
        huge.rounds = (0..(MAX_CHAT_ROUNDS as u32 + 1))
            .map(|index| ChatRound {
                index,
                question: "q".to_string(),
                answer: Vec::new(),
            })
            .collect();
        assert_eq!(huge.validate().unwrap_err(), "too_many_chat_rounds");
    }

    #[test]
    fn render_markdown_is_stable_and_keeps_thinking_code_math_table() {
        let archive = sample_archive(None);
        let markdown = render_markdown(&archive);
        assert!(markdown.starts_with("# 海岸拱廊的光影与构图\n\n## 第 1 轮"));
        assert!(markdown.contains("<details>\n<summary>思考过程 · 点击展开</summary>\n\n先确定海平线。\n\n</details>"));
        assert!(markdown.contains("```python\nprint(1)\n```"));
        assert!(markdown.contains("$$\nL = \\frac{h}{\\tan\\alpha}\n$$"));
        assert!(markdown.contains("| 时间 | 光线 |"));
        assert!(markdown.contains("![海边拱廊](https://images.example.test/chat/arcade.png)"));
        assert!(markdown.contains("> 生成 Prompt：暖砂岩拱廊，低机位"));
        // 同一归档重复渲染逐字一致（续存重渲染不移动旧轮次锚点）。
        assert_eq!(markdown, render_markdown(&archive));
    }

    #[test]
    fn merge_appends_new_rounds_and_keeps_old_rounds_char_identical() {
        let old = sample_archive(None);
        let old_markdown = render_markdown(&old);
        let incoming = sample_archive(Some(2));
        let (merged, appended) = merge_rounds(&old, &incoming);
        assert_eq!(appended, 1);
        assert_eq!(merged.rounds.len(), 3);
        assert_eq!(merged.rounds.iter().map(|r| r.index).collect::<Vec<_>>(), vec![0, 1, 2]);
        let new_markdown = render_markdown(&merged);
        // 旧两轮 Markdown 作为新 Markdown 的逐字前缀保留：旧高亮位置与文本无需迁移。
        let old_rounds_markdown = old_markdown
            .strip_suffix(&render_round(&old.rounds[1]))
            .unwrap_or(&old_markdown);
        assert!(new_markdown.starts_with(old_rounds_markdown.trim_end()));
        assert!(new_markdown.contains("```rust\nfn shadow_len() {}\n```"));
        // 再合并一次同内容：不追加、不重复。
        let (again, appended_again) = merge_rounds(&merged, &incoming);
        assert_eq!(appended_again, 0);
        assert_eq!(again.rounds.len(), 3);
    }

    #[test]
    fn image_mapping_updates_blocks_and_question_refs() {
        let mut archive = sample_archive(None);
        archive.rounds[0].question.push_str("\n![参考图](https://images.example.test/chat/user.png)");
        let mut mapping = HashMap::new();
        mapping.insert(
            "https://images.example.test/chat/arcade.png".to_string(),
            "files/inline/abcd1234.png".to_string(),
        );
        mapping.insert(
            "https://images.example.test/chat/user.png".to_string(),
            "files/inline/efgh5678.png".to_string(),
        );
        apply_image_mapping(&mut archive, &mapping, &HashSet::new());
        assert_eq!(
            archive.rounds[0].answer[2].local_path.as_deref(),
            Some("files/inline/abcd1234.png")
        );
        assert!(archive.rounds[0].question.contains("](files/inline/efgh5678.png)"));
        let markdown = render_markdown(&archive);
        assert!(markdown.contains("![海边拱廊](files/inline/abcd1234.png)"));
        // Prompt 仍随图片块保留。
        assert_eq!(archive.rounds[0].answer[2].prompt.as_deref(), Some("暖砂岩拱廊，低机位"));
    }

    #[test]
    fn normalizes_chat_source_url_for_resume_matching() {
        assert_eq!(
            normalize_source_url("https://chat.deepseek.com/a/chat/s/abc/?model=x#bottom"),
            "https://chat.deepseek.com/a/chat/s/abc"
        );
        assert_eq!(
            normalize_source_url("https://chatgpt.com/c/abc"),
            "https://chatgpt.com/c/abc"
        );
        assert_eq!(normalize_source_url("  "), "");
    }

    #[test]
    fn question_with_localized_image_dedupes_only_with_reliable_correspondence() {
        let mut old = sample_archive(None);
        old.rounds.truncate(1);
        old.rounds[0].question = "看图回答。\n![参考图](files/inline/abcd1234.png)".to_string();
        let mut incoming = old.clone();
        incoming.rounds[0].question = "看图回答。\n![参考图](https://images.example.test/ref.png)".to_string();
        incoming.rounds.push(ChatRound {
            index: 1,
            question: "第二轮追问。".to_string(),
            answer: vec![ChatBlock {
                kind: "paragraph".to_string(),
                text: "第二轮回答。".to_string(),
                ..Default::default()
            }],
        });

        // 有可靠对应（远端 URL → 同一本地内容寻址路径）：旧轮次本地引用保留，仅追加第 2 轮。
        let mut aliases = HashMap::new();
        aliases.insert(
            "https://images.example.test/ref.png".to_string(),
            "files/inline/abcd1234.png".to_string(),
        );
        let (merged, changed) = merge_rounds_with_question_images(&old, &incoming, &aliases);
        assert_eq!(changed, 1, "仅追加第 2 轮，不重复追加带图提问");
        assert_eq!(merged.rounds.len(), 2);
        assert_eq!(merged.rounds[0].question, old.rounds[0].question, "旧轮次本地图片引用必须原样保留");
        assert_eq!(merged.rounds[1].question, "第二轮追问。");

        // 没有可靠对应：不能把本地图与远端图当成同一提问，必须保留两轮（冲突不吞并）。
        let (conflict, _) = merge_rounds(&old, &incoming);
        assert!(
            conflict.rounds.iter().any(|r| r.question == old.rounds[0].question),
            "旧本地图轮次保留：{:?}",
            conflict.rounds
        );
        assert!(
            conflict
                .rounds
                .iter()
                .any(|r| r.question.contains("https://images.example.test/ref.png")),
            "无对应远端图轮次也应保留：{:?}",
            conflict.rounds
        );
    }

    #[test]
    fn same_text_different_image_identity_is_never_same_question() {
        let mut old = sample_archive(None);
        old.rounds.truncate(1);
        old.rounds[0].question = "看图回答。\n![参考图](https://images.example.test/a.png)".to_string();
        let mut incoming = old.clone();
        incoming.rounds[0].question = "看图回答。\n![参考图](https://images.example.test/b.png)".to_string();
        let (merged, changed) = merge_rounds(&old, &incoming);
        assert_eq!(merged.rounds.len(), 2, "同文字不同图片必须保留两轮：{:?}", merged.rounds);
        assert_eq!(changed, 1);
        assert_eq!(merged.rounds[0].question, old.rounds[0].question);
    }

    #[test]
    fn parenthesized_image_targets_keep_full_identity() {
        let q = "看图回答。\n![括号图](https://images.example.test/chat/ref(1).png) 结束";
        assert_eq!(
            question_image_targets(q),
            vec!["https://images.example.test/chat/ref(1).png".to_string()]
        );
        let mut old = sample_archive(None);
        old.rounds.truncate(1);
        old.rounds[0].question = "看图回答。\n![括号图](https://images.example.test/chat/ref(1).png)".to_string();
        let mut same = old.clone();
        // 相同括号 URL：同提问，不重复追加。
        let (merged_same, changed_same) = merge_rounds(&old, &same);
        assert_eq!(changed_same, 0);
        assert_eq!(merged_same.rounds.len(), 1);
        // 不同括号 URL：图片身份不同，必须保留两轮（旧占位符归一化会误合并）。
        same.rounds[0].question = "看图回答。\n![括号图](https://images.example.test/chat/ref(2).png)".to_string();
        let (merged_diff, changed_diff) = merge_rounds(&old, &same);
        assert_eq!(changed_diff, 1);
        assert_eq!(merged_diff.rounds.len(), 2);
        assert_eq!(merged_diff.rounds[0].question, old.rounds[0].question);
    }

    #[test]
    fn streaming_partial_round_is_completed_on_resume() {
        // 空回答首存（已有提问）→ 完整续存：回答必须入库，Markdown 必须更新。
        let mut empty = sample_archive(None);
        empty.rounds.truncate(1);
        empty.rounds[0].answer.clear();
        let mut complete = empty.clone();
        complete.rounds[0].answer = sample_archive(None).rounds[0].answer.clone();

        let (merged, changed) = merge_rounds(&empty, &complete);
        assert_eq!(changed, 1);
        assert_eq!(merged.rounds[0].answer.len(), 3);
        let markdown = render_markdown(&merged);
        assert!(markdown.contains("太阳高度角为 $L = h / \\tan \\alpha$。"));
        assert!(markdown.contains("```") == false);
        assert!(markdown.contains("![海边拱廊]"));
        // 再次合并同一完整归档：不重复变更。
        let (again, changed_again) = merge_rounds(&merged, &complete);
        assert_eq!(changed_again, 0);
        assert_eq!(again.rounds[0].answer.len(), 3);
    }

    #[test]
    fn streaming_half_block_and_partial_tail_text_are_replaced() {
        let complete = sample_archive(None);
        let mut partial = complete.clone();
        // 场景 A：只落了第一个思考块 + 半截段落文本。
        partial.rounds[0].answer = vec![
            complete.rounds[0].answer[0].clone(),
            ChatBlock {
                kind: "paragraph".to_string(),
                text: "太阳高度角为".to_string(),
                ..Default::default()
            },
        ];
        let (merged, changed) = merge_rounds(&partial, &complete);
        assert_eq!(changed, 1);
        assert_eq!(merged.rounds[0].answer.len(), 3);
        assert_eq!(merged.rounds[0].answer[1].text, complete.rounds[0].answer[1].text);

        // 场景 B：仅半截单段落（同块数，尾块文本增长）。
        let mut text_complete = complete.clone();
        text_complete.rounds[0].answer = vec![
            complete.rounds[0].answer[1].clone(),
            complete.rounds[0].answer[2].clone(),
        ];
        let mut partial_text = text_complete.clone();
        partial_text.rounds[0].answer = vec![ChatBlock {
            kind: "paragraph".to_string(),
            text: "太阳高度角".to_string(),
            ..Default::default()
        }];
        let (merged_text, changed_text) = merge_rounds(&partial_text, &text_complete);
        assert_eq!(changed_text, 1);
        assert_eq!(merged_text.rounds[0].answer.len(), 2);
        assert_eq!(
            merged_text.rounds[0].answer[0].text,
            "太阳高度角为 $L = h / \\tan \\alpha$。"
        );
    }

    #[test]
    fn completed_different_regenerated_answer_is_not_overwritten() {
        let old = sample_archive(None);
        let mut regenerated = old.clone();
        regenerated.rounds[0].answer[1].text = "重新生成的完全不同的回答段落。".to_string();
        let (merged, changed) = merge_rounds(&old, &regenerated);
        assert_eq!(changed, 0);
        assert_eq!(merged.rounds[0].answer[1].text, old.rounds[0].answer[1].text);
    }

    #[test]
    fn existing_local_image_path_survives_completion_adoption() {
        let complete = sample_archive(None);
        let mut stored = complete.clone();
        stored.rounds[0].answer[2].local_path = Some("files/inline/abcd1234.png".to_string());
        stored.rounds[0].answer[1].text = "太阳高度角为".to_string();
        let (merged, changed) = merge_rounds(&stored, &complete);
        assert_eq!(changed, 1);
        assert_eq!(
            merged.rounds[0].answer[2].local_path.as_deref(),
            Some("files/inline/abcd1234.png")
        );
        assert_eq!(merged.rounds[0].answer[1].text, complete.rounds[0].answer[1].text);
    }

    #[test]
    fn virtualized_index_collision_with_different_question_never_drops_round() {
        // 旧聚合 0..=2；虚拟化窗口滑动后本次只看到 3 轮但 index 重新从 0 开始。
        let mut old = sample_archive(None);
        old.rounds.push(ChatRound {
            index: 2,
            question: "旧的第三轮提问。".to_string(),
            answer: vec![ChatBlock {
                kind: "paragraph".to_string(),
                text: "旧的第三轮回答。".to_string(),
                ..Default::default()
            }],
        });
        let mut incoming = sample_archive(None);
        incoming.rounds = vec![
            ChatRound {
                index: 0,
                question: "新窗口第一问。".to_string(),
                answer: vec![ChatBlock {
                    kind: "paragraph".to_string(),
                    text: "新窗口第一答。".to_string(),
                    ..Default::default()
                }],
            },
            ChatRound {
                index: 1,
                question: "新窗口第二问。".to_string(),
                answer: vec![ChatBlock {
                    kind: "paragraph".to_string(),
                    text: "新窗口第二答。".to_string(),
                    ..Default::default()
                }],
            },
        ];
        let (merged, changed) = merge_rounds(&old, &incoming);
        assert_eq!(changed, 2);
        assert_eq!(merged.rounds.len(), 5);
        assert_eq!(
            merged.rounds.iter().map(|r| r.index).collect::<Vec<_>>(),
            vec![0, 1, 2, 3, 4]
        );
        let markdown = render_markdown(&merged);
        assert!(markdown.contains("新窗口第一问。"));
        assert!(markdown.contains("新窗口第二答。"));
        assert!(markdown.contains("旧的第三轮提问。"));
        // 重复提交同一窗口：按提问去重，不重复追加。
        let (again, changed_again) = merge_rounds(&merged, &incoming);
        assert_eq!(changed_again, 0);
        assert_eq!(again.rounds.len(), 5);
    }

    #[test]
    fn x_com_grok_keeps_conversation_id_in_normalized_url() {
        let a = normalize_source_url("https://x.com/i/grok?conversation=conv-alpha&ref=share");
        let b = normalize_source_url("https://x.com/i/grok/?conversation=conv-beta");
        let a_path = normalize_source_url("https://x.com/i/grok/conv-alpha#top");
        assert_eq!(a, "https://x.com/i/grok/conv-alpha");
        assert_eq!(b, "https://x.com/i/grok/conv-beta");
        assert_eq!(a_path, a);
        assert_ne!(a, b);
        // 无会话 ID 时退回站点入口，仍不携带 query。
        assert_eq!(
            normalize_source_url("https://x.com/i/grok?foo=bar"),
            "https://x.com/i/grok"
        );
        // 兼容 www/twitter 主机且保留主机形态。
        assert_eq!(
            normalize_source_url("https://www.x.com/i/grok?conversation=conv-gamma"),
            "https://www.x.com/i/grok/conv-gamma"
        );
    }

    #[test]
    fn dropped_images_are_removed_from_blocks_and_question() {
        let mut archive = sample_archive(None);
        archive.rounds[0].question.push_str("\n![占位图](https://images.example.test/blank.gif)");
        let mut dropped = HashSet::new();
        dropped.insert("https://images.example.test/blank.gif".to_string());
        dropped.insert("https://images.example.test/chat/arcade.png".to_string());
        apply_image_mapping(&mut archive, &HashMap::new(), &dropped);
        assert!(archive.rounds[0].answer.iter().all(|b| b.kind != "image"));
        assert!(!archive.rounds[0].question.contains("blank.gif"));
        let markdown = render_markdown(&archive);
        assert!(!markdown.contains("blank.gif"));
        assert!(!markdown.contains("arcade.png"));
    }
}
