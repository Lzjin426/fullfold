//! AI 对话剪藏的阅读器展示规划：不修改原文与高亮锚点，只在展示层派生。
//!
//! - 隐藏核心渲染的「第 N 轮 / 我的提问 / AI 回答」小标，改为：提问包成无边框柔和块面
//!   （`> [!FFASK]`，由 `reader_blocks` 的 block surface 着色），回答保持正文平铺；
//! - 思考过程 `<details>` 压成单行紧凑 HTML，交给现有 details 折叠块默认收起；
//! - 提问块面用插入事件记入 `IndentMap`，原文与划词高亮/批注偏移一字不改。

use std::ops::Range;

use fullfold_core::chat::{ChatArchive, THINKING_SUMMARY};
use gpui_kit::component::Theme;
use gpui_kit::*;

use crate::palette::{RADIUS_CARD, chat_ask_bg};
use crate::ui::reader_inline_html::InlineHtmlRewrite;

/// 提问块面：极淡无边框柔和底，只做角色区分，不与 AI 正文抢层级。
pub(crate) fn ask_surface(theme: &Theme) -> Div {
    div()
        .my(px(6.))
        .px(px(14.))
        .py(px(10.))
        .rounded(px(RADIUS_CARD))
        .bg(chat_ask_bg(theme.is_dark()))
}

/// 提问块面的 GFM block surface 名（`> [!FFASK]` 解析后转小写匹配）。
pub(crate) const ASK_SURFACE: &str = "ffask";
/// 插入到每条提问前的 blockquote 标记行（后接 `> ` 让首行进入同一引用块）。
pub(crate) const ASK_MARKER: &str = "> [!FFASK]\n> ";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChatDisplayPlan {
    pub rewrites: Vec<InlineHtmlRewrite>,
    pub inserts: Vec<(usize, String)>,
}

impl ChatDisplayPlan {
    pub(crate) fn is_empty(&self) -> bool {
        self.rewrites.is_empty() && self.inserts.is_empty()
    }
}

/// 平台徽标文案（优先站点显示名，缺省退回站点标识）。
pub(crate) fn platform_label(archive: &ChatArchive) -> String {
    let label = archive.platform_label.trim();
    if !label.is_empty() {
        label.to_string()
    } else {
        archive.platform.trim().to_string()
    }
}

/// 模型名（空串视作未识别）。
pub(crate) fn model_label(archive: &ChatArchive) -> Option<String> {
    archive
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// 轮次数文案；无轮次时不显示。
pub(crate) fn rounds_label(archive: &ChatArchive) -> Option<String> {
    let n = archive.rounds.len();
    (n > 0).then(|| crate::i18n::tf("{} 轮对话", &[("0", n.to_string())]))
}

/// 只读元信息三段：平台 · 模型 · N 轮对话。
pub(crate) fn meta_parts(archive: &ChatArchive) -> (String, Option<String>, Option<String>) {
    (
        platform_label(archive),
        model_label(archive),
        rounds_label(archive),
    )
}

/// 思考过程折叠摘要是否应默认收起（仅对话思考块；普通 `<details>` 保持展开）。
pub(crate) fn thinking_is_default_folded(summary: &str) -> bool {
    summary.trim() == THINKING_SUMMARY
}

/// 在 `from` 之后找到整行等于 `needle` 的首行，返回该行内 `needle` 的字节区间。
fn find_exact_line(md: &str, needle: &str, from: usize) -> Option<(usize, usize)> {
    let mut pos = from.min(md.len());
    while pos <= md.len() {
        let line_end = md[pos..].find('\n').map(|i| pos + i).unwrap_or(md.len());
        let line = &md[pos..line_end];
        if line.trim() == needle {
            let start = pos + line.find(needle).unwrap_or(0);
            return Some((start, start + needle.len()));
        }
        if line_end == md.len() {
            break;
        }
        pos = line_end + 1;
    }
    None
}

fn hide(range: Range<usize>) -> InlineHtmlRewrite {
    InlineHtmlRewrite {
        src: range,
        replacement: String::new(),
    }
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// 把思考正文压成单行 `<details>` HTML：无空行（CommonMark HTML 块不会提前截断），
/// 内容按行转 `<p>` 并做 HTML 转义，交给现有 DetailsBlockView + HTML TextView 渲染。
pub(crate) fn thinking_block_html(body: &str) -> String {
    let mut out = format!(
        "<details><summary>{}</summary>",
        escape_html(THINKING_SUMMARY)
    );
    for line in body.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            continue;
        }
        out.push_str("<p>");
        out.push_str(&escape_html(line));
        out.push_str("</p>");
    }
    out.push_str("</details>");
    out
}

fn thinking_rewrites(md: &str) -> Vec<InlineHtmlRewrite> {
    let prefix = format!("<details>\n<summary>{THINKING_SUMMARY}</summary>\n\n");
    let close = "\n\n</details>";
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = md[from..].find(&prefix) {
        let start = from + rel;
        let body_start = start + prefix.len();
        let Some(close_rel) = md[body_start..].find(close) else {
            break;
        };
        let body_end = body_start + close_rel;
        let end = body_end + close.len();
        let body = md[body_start..body_end].trim();
        out.push(InlineHtmlRewrite {
            src: start..end,
            replacement: thinking_block_html(body),
        });
        from = end;
    }
    out
}

/// 基于核心稳定 Markdown 与归档派生展示规划；任何未预期的格式漂移都安全跳过，不 panic。
pub(crate) fn display_plan(md: &str, archive: &ChatArchive) -> ChatDisplayPlan {
    let mut plan = ChatDisplayPlan::default();
    let mut cursor = 0usize;
    for round in &archive.rounds {
        let heading = format!("## 第 {} 轮", round.index + 1);
        if let Some((start, end)) = find_exact_line(md, &heading, cursor) {
            plan.rewrites.push(hide(start..end));
            cursor = end;
        }
        let question = round.question.trim();
        if question.is_empty() {
            continue;
        }
        let Some((label_start, label_end)) = find_exact_line(md, "**我的提问**", cursor) else {
            continue;
        };
        plan.rewrites.push(hide(label_start..label_end));
        cursor = label_end;
        let mut header = label_end;
        while header < md.len() {
            let Some(ch) = md[header..].chars().next() else {
                break;
            };
            if !ch.is_whitespace() {
                break;
            }
            header += ch.len_utf8();
        }
        let Some(q_start) = (md[header..].starts_with(question))
            .then_some(header)
            .or_else(|| md[label_end..].find(question).map(|off| label_end + off))
        else {
            continue;
        };
        let q_end = q_start + question.len();
        plan.inserts.push((q_start, ASK_MARKER.to_string()));
        for (off, _) in md[q_start..q_end].match_indices('\n') {
            plan.inserts.push((q_start + off + 1, "> ".to_string()));
        }
        cursor = q_end;
        if let Some((label_start, label_end)) = find_exact_line(md, "**AI 回答**", cursor)
            && md[cursor..label_start].trim().is_empty()
        {
            plan.rewrites.push(hide(label_start..label_end));
            cursor = label_end;
        }
    }
    plan.rewrites.extend(thinking_rewrites(md));
    plan.rewrites.sort_by_key(|r| r.src.start);
    plan.inserts.sort_by_key(|(pos, _)| *pos);
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use fullfold_core::chat::{ChatBlock, ChatRound};

    fn archive(rounds: Vec<ChatRound>) -> ChatArchive {
        ChatArchive {
            platform: "deepseek".into(),
            platform_label: "DeepSeek".into(),
            model: Some("deepseek-chat".into()),
            title: "示例对话".into(),
            source_url: "https://chat.deepseek.com/a/chat/s/demo".into(),
            scope: "whole".into(),
            rounds,
            clip: None,
            captured_at: "2026-12-25T00:00:00Z".into(),
            updated_at: String::new(),
        }
    }

    fn block(kind: &str, text: &str) -> ChatBlock {
        ChatBlock {
            kind: kind.into(),
            text: text.into(),
            lang: (kind == "code").then(|| "rust".into()),
            collapsed: Some(kind == "thinking"),
            url: None,
            local_path: (kind == "image").then(|| "files/chat/a.png".into()),
            prompt: (kind == "image").then(|| "a cat".into()),
            alt: (kind == "image").then(|| "cat".into()),
            width: None,
            height: None,
            title: None,
        }
    }

    #[::core::prelude::v1::test]
    fn plan_hides_labels_and_wraps_question_in_soft_surface() {
        let rounds = vec![ChatRound {
            index: 0,
            question: "第一问\n\n第二段".into(),
            answer: vec![block("paragraph", "第一答")],
        }];
        let a = archive(rounds);
        let md = fullfold_core::chat::render_markdown(&a);
        let plan = display_plan(&md, &a);
        let texts: Vec<_> = plan
            .rewrites
            .iter()
            .map(|r| md[r.src.clone()].to_string())
            .collect();
        assert!(texts.contains(&"## 第 1 轮".to_string()), "{texts:?}");
        assert!(texts.contains(&"**我的提问**".to_string()), "{texts:?}");
        assert!(texts.contains(&"**AI 回答**".to_string()), "{texts:?}");
        assert_eq!(plan.inserts[0].1, ASK_MARKER);
        assert!(plan.inserts.iter().filter(|(_, s)| s == "> ").count() >= 2);
        assert_eq!(
            meta_parts(&a),
            (
                "DeepSeek".into(),
                Some("deepseek-chat".into()),
                Some("1 轮对话".into())
            )
        );
    }

    #[::core::prelude::v1::test]
    fn thinking_block_is_compact_single_html_block_and_folded_by_default() {
        let rounds = vec![ChatRound {
            index: 0,
            question: "问".into(),
            answer: vec![
                block("thinking", "先想 <A&B>\n再验证"),
                block("paragraph", "答"),
            ],
        }];
        let a = archive(rounds);
        let md = fullfold_core::chat::render_markdown(&a);
        let plan = display_plan(&md, &a);
        let html = plan
            .rewrites
            .iter()
            .find(|r| md[r.src.clone()].starts_with("<details>"))
            .map(|r| r.replacement.clone())
            .expect("thinking rewrite");
        assert!(!html.contains('\n'), "{html}");
        assert!(html.contains("&lt;A&amp;B&gt;"), "{html}");
        assert!(thinking_is_default_folded(THINKING_SUMMARY));
        assert!(!thinking_is_default_folded("其他详情"));
        assert!(thinking_block_html("x").starts_with(&format!(
            "<details><summary>{THINKING_SUMMARY}</summary>"
        )));
    }

    #[::core::prelude::v1::test]
    fn answer_blocks_keep_code_lang_formula_table_and_local_image_prompt() {
        let rounds = vec![ChatRound {
            index: 0,
            question: "写代码".into(),
            answer: vec![
                block("thinking", "推导"),
                block("formula", "\\frac{1}{2}"),
                block("code", "fn main() {}"),
                block("table", "| a | b |\n|---|---|\n| 1 | 2 |"),
                block("image", ""),
                block("source", "https://example.com"),
            ],
        }];
        let a = archive(rounds);
        let md = fullfold_core::chat::render_markdown(&a);
        let plan = display_plan(&md, &a);
        let mut display = md.clone();
        // 只应用改写（不插入）足以验证回答块未被破坏。
        for r in plan.rewrites.iter().rev() {
            display.replace_range(r.src.clone(), &r.replacement);
        }
        assert!(display.contains("```rust\nfn main() {}\n```"), "{display}");
        assert!(display.contains("$$\n\\frac{1}{2}\n$$"), "{display}");
        assert!(display.contains("| a | b |"), "{display}");
        assert!(display.contains("![cat](files/chat/a.png)"), "{display}");
        assert!(display.contains("> 生成 Prompt：a cat"), "{display}");
        assert!(display.contains("https://example.com"), "{display}");
    }

    #[::core::prelude::v1::test]
    fn chat_display_maps_question_and_answer_offsets_without_drift() {
        let rounds = vec![ChatRound {
            index: 0,
            question: "第一问".into(),
            answer: vec![block("thinking", "推导"), block("paragraph", "独特回答")],
        }];
        let a = archive(rounds);
        let md = fullfold_core::chat::render_markdown(&a);
        let plan = display_plan(&md, &a);
        let (display, map) = crate::ui::reader_pane::IndentMap::build_display_with_chat_translation(
            &md,
            false,
            "",
            "",
            None,
            Some(&plan),
        );
        assert!(display.contains("> [!FFASK]\n> 第一问"), "{display}");
        assert!(!display.contains("**我的提问**"), "{display}");
        assert!(!display.contains("**AI 回答**"), "{display}");
        for text in ["第一问", "独特回答"] {
            let d_start = display.find(text).expect("display text");
            let src = map.to_source(d_start..d_start + text.len());
            assert_eq!(&md[src.clone()], text);
            let back = map.to_display(src);
            assert_eq!(&display[back], text);
        }
        let data = crate::ui::reader_blocks::DetailsData {
            summary: THINKING_SUMMARY.into(),
            body_html: "<p>x</p>".into(),
        };
        assert!(data.folded_by_default());
    }

    #[::core::prelude::v1::test]
    fn non_chat_markdown_gets_empty_plan() {
        let md = "# 普通文章\n\n正文\n";
        let a = archive(Vec::new());
        let plan = display_plan(md, &a);
        assert!(plan.rewrites.is_empty());
        assert!(plan.inserts.is_empty());
        assert!(plan.is_empty());
    }
}
