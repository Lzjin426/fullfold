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

fn default_scope() -> String {
    "whole".to_string()
}

/// AI 对话 URL 规范化：去掉查询串、片段与尾斜杠，同一对话的续存匹配键唯一。
pub fn normalize_source_url(raw: &str) -> String {
    let value = raw.trim();
    if value.is_empty() {
        return String::new();
    }
    match url::Url::parse(value) {
        Ok(mut url) => {
            url.set_query(None);
            url.set_fragment(None);
            let mut text = url.to_string();
            while text.ends_with('/') {
                text.pop();
            }
            text
        }
        Err(_) => value.trim_end_matches('/').to_string(),
    }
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

/// 把图片映射（原始 URL → 本地相对路径）回填到对话归档与提问内联图片引用。
pub fn apply_image_mapping(
    archive: &mut ChatArchive,
    mapping: &HashMap<String, String>,
    dropped: &HashSet<String>,
) {
    let rewrite_question = |question: &str| -> String {
        let mut out = question.to_string();
        for (url, local) in mapping {
            out = out.replace(&format!("]({url})"), &format!("]({local})"));
        }
        for url in dropped {
            // 去掉被拒占位图留下的空图引用。
            let needle = format!("]({url})");
            while let Some(end) = out.find(&needle) {
                let start = out[..end].rfind("![").unwrap_or(end);
                let after = end + needle.len();
                out.replace_range(start..after, "");
            }
        }
        out.trim().to_string()
    };
    for round in &mut archive.rounds {
        round.question = rewrite_question(&round.question);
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
}

/// 同对话续存合并：旧轮次原样保留（保护划词高亮/批注锚点），只追加新轮次。
/// 返回 `(合并后的归档, 实际追加轮次数)`。
pub fn merge_rounds(old: &ChatArchive, incoming: &ChatArchive) -> (ChatArchive, usize) {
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
    let mut appended = 0usize;
    for round in &incoming.rounds {
        match merged.rounds.iter_mut().find(|r| r.index == round.index) {
            Some(existing) => {
                // 已存在的轮次以旧内容为准；仅当旧轮次为空（例如上次只落了提问）时补齐。
                if existing.question.trim().is_empty()
                    && !round.question.trim().is_empty()
                    && existing.answer.is_empty()
                {
                    *existing = round.clone();
                }
            }
            None => {
                merged.rounds.push(round.clone());
                appended += 1;
            }
        }
    }
    merged.rounds.sort_by_key(|round| round.index);
    (merged, appended)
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
}
