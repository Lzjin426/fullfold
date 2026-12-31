//! X 与小红书七场景共享阅读 UI：
//! 短帖无重复标题、作者/时间/来源、连续帖与引用标识、多图原序保比例轮播图集、
//! 视频笔记标识、纯文字与缺图提示。
//!
//! 轮播图集以占位注释插入展示用 Markdown 的最前方，成为正文 `TextView`
//! 滚动流内的第一块内容，随正文整页滚动；占位插入经 `IndentMap` 的 rewrite
//! 精确记录，原文高亮、批注、目录、查找与导出偏移保持不变。

use std::collections::HashSet;

use gpui_kit::component::text::markdown_ast::Node;

use crate::image_adopt::{canonical_dest_key, is_local_image_dest};
use crate::palette::inner_border_radius;

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SocialKind {
    X,
    Xiaohongshu,
    Jike,
    Telegram,
}

impl SocialKind {
    fn label(self) -> String {
        match self {
            Self::X => "X".to_string(),
            Self::Xiaohongshu => crate::i18n::t("小红书").to_string(),
            Self::Jike => crate::i18n::t("即刻").to_string(),
            Self::Telegram => "Telegram".to_string(),
        }
    }

    fn default_monogram(self) -> &'static str {
        match self {
            Self::X => "𝕏",
            Self::Xiaohongshu => "红",
            Self::Jike => "即",
            Self::Telegram => "T",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SocialMediaSlot {
    Local { dest: String, index: usize },
    Missing { url: String, index: usize },
}

/// 社交图集在展示 Markdown 中的单行占位注释（独立块，解析为空 HTML 根）。
pub(crate) const SOCIAL_DECK_COMMENT: &str = "<!--fullfold-social-deck-->";
/// 插入展示 Markdown 头部（偏移 0）的图集块标记；注释后留空行保证独立成块。
pub(crate) const SOCIAL_DECK_MARKER: &str = "<!--fullfold-social-deck-->\n\n";

/// 图集点击动作：左右切换或直接点选缩略图下标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SocialDeckNav {
    Prev,
    Next,
    Select(usize),
}

impl SocialDeckNav {
    /// 把动作作用到阅读器状态上并返回新的展示下标。
    pub(crate) fn apply(self, clip: &mut ClipReaderState, count: usize) -> usize {
        match self {
            Self::Prev => clip.step_social_media_ix(-1, count),
            Self::Next => clip.step_social_media_ix(1, count),
            Self::Select(ix) => clip.set_social_media_ix(ix, count),
        }
    }
}

/// X / 小红书条目且图集槽位 ≥2 时，返回插入展示 Markdown 头部（偏移 0）的占位标记；
/// 单图或非 X / 小红书返回空串（不生成图集块）。
pub(crate) fn social_deck_marker(item: &Item, markdown: &str) -> &'static str {
    if detect_social_kind_in(item, markdown).is_none() {
        return "";
    }
    if collect_social_media_slots(item, markdown).len() >= 2 {
        SOCIAL_DECK_MARKER
    } else {
        ""
    }
}

/// 图集本地槽位目标列表（仅 X / 小红书且槽位 ≥2 时非空），供后台预生成迷你缩略图。
pub(crate) fn social_local_dests(item: &Item, markdown: &str) -> Vec<String> {
    if detect_social_kind_in(item, markdown).is_none() {
        return Vec::new();
    }
    let slots = collect_social_media_slots(item, markdown);
    if slots.len() < 2 {
        return Vec::new();
    }
    slots
        .into_iter()
        .filter_map(|slot| match slot {
            SocialMediaSlot::Local { dest, .. } => Some(dest),
            SocialMediaSlot::Missing { .. } => None,
        })
        .collect()
}

/// 识别是否属于 X 短帖/连续帖、小红书笔记、即刻短帖或 Telegram 消息。
/// 即刻长文带 `<!--fullfold-jike-article-->` 标记，走普通文章样式。
pub(crate) fn detect_social_kind_in(item: &Item, markdown: &str) -> Option<SocialKind> {
    if is_x_tweet_source(item) {
        return Some(SocialKind::X);
    }
    let site = fullfold_core::sites::display_site_name(item.source_url.as_deref());
    let is_xhs_site = site.as_deref() == Some("小红书");
    let is_xhs_platform = item.platform.as_deref().is_some_and(|p| {
        p == "小红书" || p.eq_ignore_ascii_case("xiaohongshu") || p.eq_ignore_ascii_case("xhs")
    });
    if is_xhs_site || is_xhs_platform {
        return Some(SocialKind::Xiaohongshu);
    }
    if site.as_deref() == Some("即刻") {
        if markdown.starts_with("<!--fullfold-jike-article-->") {
            return None;
        }
        return Some(SocialKind::Jike);
    }
    if site.as_deref() == Some("Telegram") {
        return Some(SocialKind::Telegram);
    }
    None
}

/// 旧调用方（没有 Markdown 上下文）沿用原行为；新调用方应传 Markdown 以区分即刻长文。
pub(crate) fn detect_social_kind(item: &Item) -> Option<SocialKind> {
    detect_social_kind_in(item, "")
}

pub(crate) use self::dedup::{
    avatar_cache_paths, format_social_timestamp, resolve_social_avatar_path, split_social_author,
};

/// 社交短帖是否隐藏顶部大标题：
/// - X 复用 `should_hide_duplicate_title`；
/// - 小红书无独立标题（空 / 默认占位「小红书笔记」/ 与正文首段前缀重合）时隐藏，独立标题保留。
pub(crate) fn should_hide_social_title(item: &Item, kind: SocialKind, markdown: &str) -> bool {
    match kind {
        SocialKind::X => should_hide_duplicate_title(item, markdown),
        SocialKind::Jike | SocialKind::Telegram => true,
        SocialKind::Xiaohongshu => {
            let raw = item.title.trim();
            if raw.is_empty() || raw == "小红书笔记" {
                return true;
            }
            let (core_title, had_ellipsis) = strip_trailing_ellipsis(raw);
            let title_norm = normalize_title_match_chars(core_title);
            let title_chars = title_norm.chars().count();
            if title_chars == 0 {
                return true;
            }
            let Some(first_para) = first_body_paragraph_text(markdown) else {
                return false;
            };
            let para_norm = normalize_title_match_chars(&first_para);
            if !para_norm.starts_with(&title_norm) {
                return false;
            }
            let para_chars = para_norm.chars().count();
            if para_norm == title_norm {
                return true;
            }
            if had_ellipsis {
                return title_chars >= 4;
            }
            title_chars >= 12 || title_chars * 10 >= para_chars * 6
        }
    }
}

/// 识别扩展生成的 X 连续帖标记（以 `**1 / N**` 开头且含 `\n\n---\n\n` 分隔线）。
pub(crate) fn detect_thread_count(markdown: &str) -> Option<usize> {
    let trimmed = markdown.trim_start();
    let rest = trimmed.strip_prefix("**1 / ")?;
    let end = rest.find("**")?;
    let n: usize = rest[..end].trim().parse().ok()?;
    if n >= 2 && (trimmed.contains("\n\n---\n\n") || trimmed.contains("\r\n\r\n---\r\n\r\n")) {
        Some(n)
    } else {
        None
    }
}

/// 识别扩展生成的引用帖块（`> **引用 ...` 或 `> **Quote ...`）。
pub(crate) fn has_quote_block(markdown: &str) -> bool {
    markdown.lines().any(|line| {
        let t = line.trim_start();
        t.starts_with("> **引用") || t.starts_with("> **Quote")
    })
}

/// 归一化图片目标键：本地图走 canonical dest key，远程图保留原样。
pub(crate) fn social_image_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if is_local_image_dest(trimmed) {
        canonical_dest_key(trimmed)
    } else {
        trimmed.to_string()
    }
}

/// 图集槽位对应的归一化键。
pub(crate) fn social_slot_key(slot: &SocialMediaSlot) -> String {
    match slot {
        SocialMediaSlot::Local { dest, .. } => social_image_key(dest),
        SocialMediaSlot::Missing { url, .. } => social_image_key(url),
    }
}

/// 若 `dest` 命中顶部社交图集的某个槽位，返回 `(槽位下标, 槽位总数)`。
/// 仅 X / 小红书且槽位 ≥2（图集实际展示）时有效。
pub(crate) fn social_deck_slot_match(
    item: &Item,
    markdown: &str,
    dest: &str,
) -> Option<(usize, usize)> {
    if detect_social_kind_in(item, markdown).is_none() {
        return None;
    }
    let wanted = social_image_key(dest);
    if wanted.is_empty() {
        return None;
    }
    let slots = collect_social_media_slots(item, markdown);
    if slots.len() < 2 {
        return None;
    }
    slots
        .iter()
        .position(|slot| social_slot_key(slot) == wanted)
        .map(|index| (index, slots.len()))
}

fn collect_md_images(node: &Node, out: &mut Vec<String>) {
    match node {
        Node::Image(image) => out.push(image.url.clone()),
        _ => {
            if let Some(children) = node.children() {
                for child in children {
                    collect_md_images(child, out);
                }
            }
        }
    }
}

/// 收集顶层纯图片段落的目标：排除引用块/列表等嵌套节点，以及带外链包装的卡片图。
/// 同时返回整篇 Markdown 中所有图片目标键（含引用/卡片/行内图），
/// 用于阻止引用/卡片图从失败列表回灌，并决定是否允许回退到 `item.inline_images`。
fn collect_top_level_image_paragraphs(markdown: &str) -> (Vec<String>, HashSet<String>) {
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let Ok(Ok(root)) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(markdown, &options)
    })) else {
        return (Vec::new(), HashSet::new());
    };
    let mut all_urls = Vec::new();
    collect_md_images(&root, &mut all_urls);
    let all_keys = all_urls
        .into_iter()
        .map(|url| social_image_key(&url))
        .filter(|key| !key.is_empty())
        .collect::<HashSet<_>>();
    let Node::Root(root) = root else {
        return (Vec::new(), all_keys);
    };
    let mut out = Vec::new();
    for child in &root.children {
        let Node::Paragraph(paragraph) = child else {
            continue;
        };
        let Some((image, link)) = super::image_resize::image_paragraph_image(paragraph) else {
            continue;
        };
        if link.is_some() {
            // 外链包装的卡片图留在卡片/引用原位，不并入主帖图集。
            continue;
        }
        let trimmed = image.url.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }
    (out, all_keys)
}

/// 同篇笔记可打开灯箱的本地图片目标（按正文呈现顺序）：
/// - X / 小红书多图先取顶部社交图集里的本地槽位（跳过缺失远程占位）；
/// - 再按 Markdown 出现顺序补充图集外仍可点击的本地图片（如引用/卡片图）；
/// - 正文解析不到本地图片时回退 `item.inline_images`（旧条目/无图正文）。
pub(crate) fn article_media_dests(item: &Item, markdown: &str) -> Vec<String> {
    fn push_dest(out: &mut Vec<String>, seen: &mut HashSet<String>, raw: &str) {
        if !is_local_image_dest(raw) {
            return;
        }
        let key = canonical_dest_key(raw);
        if key.is_empty() || !seen.insert(key) {
            return;
        }
        out.push(raw.trim().to_string());
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if detect_social_kind_in(item, markdown).is_some() {
        let slots = collect_social_media_slots(item, markdown);
        if slots.len() >= 2 {
            for slot in &slots {
                if let SocialMediaSlot::Local { dest, .. } = slot {
                    push_dest(&mut out, &mut seen, dest);
                }
            }
        }
    }
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(markdown, &options)
    }))
    .ok()
    .and_then(|result| result.ok());
    if let Some(node) = parsed.as_ref() {
        let mut urls = Vec::new();
        collect_md_images(node, &mut urls);
        for url in &urls {
            push_dest(&mut out, &mut seen, url);
        }
    }
    if out.is_empty() {
        for image in &item.inline_images {
            push_dest(&mut out, &mut seen, &image.path);
        }
    }
    out
}

/// 按正文出现顺序收集本地已存图片与未能保存的远程占位图片。
pub(crate) fn collect_social_media_slots(item: &Item, markdown: &str) -> Vec<SocialMediaSlot> {
    // X 长文也可能使用 /status/ 链接。图集、正文去重和图片定位共用此入口。
    if x_post::is_article(markdown) && is_x_tweet_source(item) {
        return Vec::new();
    }
    let mut slots = Vec::new();
    let mut seen_local = HashSet::new();
    let mut seen_remote = HashSet::new();

    let (md_urls, all_md_keys) = collect_top_level_image_paragraphs(markdown);

    for raw in &md_urls {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with("data:") || trimmed.starts_with('#') {
            continue;
        }
        if is_local_image_dest(trimmed) {
            let key = canonical_dest_key(trimmed);
            if !key.is_empty() && seen_local.insert(key) {
                let index = slots.len();
                slots.push(SocialMediaSlot::Local {
                    dest: trimmed.to_string(),
                    index,
                });
            }
        } else if seen_remote.insert(trimmed.to_string()) {
            let index = slots.len();
            slots.push(SocialMediaSlot::Missing {
                url: trimmed.to_string(),
                index,
            });
        }
    }

    if slots.is_empty() && all_md_keys.is_empty() {
        for image in &item.inline_images {
            let trimmed = image.path.trim();
            if is_local_image_dest(trimmed) {
                let key = canonical_dest_key(trimmed);
                if !key.is_empty() && seen_local.insert(key) {
                    let index = slots.len();
                    slots.push(SocialMediaSlot::Local {
                        dest: trimmed.to_string(),
                        index,
                    });
                }
            }
        }
    }

    for failed in &item.failed_images {
        let trimmed = failed.trim();
        if trimmed.is_empty() {
            continue;
        }
        // 引用推文 / 外链卡片里的图片已在 Markdown 中，不得再从失败列表并入图集。
        if all_md_keys.contains(&social_image_key(trimmed)) {
            continue;
        }
        if seen_remote.insert(trimmed.to_string()) {
            let index = slots.len();
            slots.push(SocialMediaSlot::Missing {
                url: trimmed.to_string(),
                index,
            });
        }
    }

    slots
}

fn author_monogram(name: &str, kind: SocialKind) -> String {
    let trimmed = name.trim().trim_start_matches('@');
    trimmed
        .chars()
        .find(|c| !c.is_whitespace())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| kind.default_monogram().to_string())
}

impl AppView {
    fn social_badge(&self, text: impl Into<SharedString>) -> Div {
        let p = self.palette;
        div()
            .px(px(7.)).py(px(1.5)).rounded(px(999.))
            .bg(p.subtle).border_1().border_color(p.divider)
            .text_size(px(11.)).line_height(relative(1.25)).text_color(p.text_secondary)
            .child(text.into())
    }

    pub(super) fn render_social_header(
        &self,
        item: &Item,
        kind: SocialKind,
        markdown: &str,
        slots: &[SocialMediaSlot],
        font_size: f32,
        weak: WeakEntity<AppView>,
    ) -> Div {
        let p = self.palette;
        let hide_title = should_hide_social_title(item, kind, markdown);
        let (display_name, handle) = item
            .author
            .as_deref()
            .map(split_social_author)
            .filter(|(name, _)| !name.is_empty())
            .unwrap_or_else(|| (kind.label(), None));
        let monogram = author_monogram(&display_name, kind);
        let timestamp = format_social_timestamp(item.published_at.as_deref());
        let thread_count = detect_thread_count(markdown);
        let has_quote = has_quote_block(markdown);
        let videos = item.effective_videos();

        let mut wrap = v_flex().w_full().gap(px(10.));
        if !hide_title {
            wrap = wrap.child(
                div()
                    .text_size(px((font_size + 5.0).clamp(19.0, 24.0)))
                    .line_height(relative(1.38))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(item.title.clone()),
            );
        }

        let dir = self.clip_reader.as_ref().and_then(|c| c.dir.as_deref());
        let avatar = if let Some(path) = resolve_social_avatar_path(item, dir) {
            let inner_r = inner_border_radius(18., 1.);
            div()
                .w(px(36.)).h(px(36.)).rounded(px(18.)).flex_shrink_0()
                .bg(p.subtle).border_1().border_color(p.divider)
                .overflow_hidden()
                .child(img(path).w_full().h_full().rounded(px(inner_r)).object_fit(ObjectFit::Cover))
        } else {
            div()
                .w(px(36.)).h(px(36.)).rounded(px(18.)).flex_shrink_0()
                .bg(p.subtle).border_1().border_color(p.divider)
                .flex().items_center().justify_center()
                .text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(p.text_secondary)
                .child(monogram)
        };

        let mut name_row = h_flex().gap(px(6.)).items_center().flex_wrap().child(
            div()
                .text_size(px(14.)).line_height(relative(1.25))
                .font_weight(FontWeight::SEMIBOLD).text_color(p.text)
                .child(display_name),
        );
        if let Some(h) = handle {
            name_row = name_row.child(
                div().text_size(px(12.)).line_height(relative(1.25)).text_color(p.text_tertiary).child(h),
            );
        }

        let mut meta_row = h_flex().gap(px(6.)).items_center().flex_wrap();
        if let Some(ts) = timestamp {
            meta_row = meta_row.child(
                div().text_size(px(12.)).line_height(relative(1.25)).text_color(p.text_tertiary).child(ts),
            );
        }
        if let Some(n) = thread_count {
            meta_row = meta_row.child(self.social_badge(crate::i18n::tf(
                "连续帖 · {n} 条",
                &[("n", n.to_string())],
            )));
        }
        if has_quote {
            meta_row = meta_row.child(self.social_badge(crate::i18n::t("含引用")));
        }
        if !videos.is_empty() {
            let label = if item.duration_ms > 0 {
                crate::i18n::tf("视频 · {dur}", &[("dur", duration_label(item.duration_ms))])
            } else {
                crate::i18n::t("视频笔记").to_string()
            };
            meta_row = meta_row.child(self.social_badge(label));
        }
        if slots.len() >= 2 {
            meta_row = meta_row.child(self.social_badge(crate::i18n::tf(
                "{n} 张图",
                &[("n", slots.len().to_string())],
            )));
        }

        let identity = h_flex()
            .gap(px(10.))
            .items_center()
            .flex_1()
            .min_w(px(0.))
            .child(avatar)
            .child(v_flex().gap(px(3.)).min_w(px(0.)).child(name_row).child(meta_row));

        let mark = match kind {
            SocialKind::X => div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child("𝕏"),
            SocialKind::Xiaohongshu => div().w(px(16.)).h(px(16.)).rounded(px(5.)).bg(rgb(0xE74A56))
                .flex().items_center().justify_center().text_size(px(9.5)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xFFFFFF)).child("红"),
            SocialKind::Jike => {
                let (bg, fg) = crate::palette::jike_badge_colors();
                div().w(px(16.)).h(px(16.)).rounded(px(5.)).bg(bg)
                    .flex().items_center().justify_center().text_size(px(9.5)).font_weight(FontWeight::SEMIBOLD).text_color(fg).child("即")
            }
            SocialKind::Telegram => {
                let (bg, fg) = crate::palette::telegram_badge_colors();
                div().w(px(16.)).h(px(16.)).rounded(px(8.)).bg(bg)
                    .flex().items_center().justify_center().text_size(px(9.5)).font_weight(FontWeight::SEMIBOLD).text_color(fg).child("T")
            }
        };

        let mut source_btn = h_flex().id("rp:source-line").flex_shrink_0().h(px(26.)).px(px(9.)).rounded(px(999.))
            .border_1().border_color(p.divider).gap(px(5.)).items_center().text_size(px(12.)).text_color(p.text_secondary)
            .child(mark).child(kind.label());
        if let Some(u) = item.open_source_url().map(str::to_string) {
            source_btn = source_btn
                .cursor_pointer()
                .hover(|s| s.bg(p.subtle).text_color(p.text))
                .child(icon_el(IconName::ExternalLink, 11., p.text_tertiary))
                .on_click(super::head_block::reader_head_listener(weak.clone(), move |this, _: &ClickEvent, _, cx| {
                    this.bg.send(Job::OpenUrl(u.clone()));
                    cx.notify();
                }));
        }

        let top_row = h_flex()
            .id("rp:tweet-head")
            .w_full()
            .gap(px(12.))
            .items_center()
            .justify_between()
            .child(identity)
            .child(source_btn);

        wrap.child(top_row)
    }

    pub(super) fn render_social_missing_banner(
        &self,
        item: &Item,
        slots: &[SocialMediaSlot],
        weak: WeakEntity<AppView>,
    ) -> Option<Div> {
        let failed = item.failed_images.len();
        if failed == 0 || item.failed_images_dismissed {
            return None;
        }
        let p = self.palette;
        let saved = slots.iter().filter(|s| matches!(s, SocialMediaSlot::Local { .. })).count();
        let total = saved + failed;
        let message = if saved > 0 {
            crate::i18n::tf(
                "已保存 {saved} / {total} 张图片，{failed} 张未能保存到本地（已保留原位置）",
                &[
                    ("saved", saved.to_string()),
                    ("total", total.to_string()),
                    ("failed", failed.to_string()),
                ],
            )
        } else {
            crate::i18n::tf(
                "有 {failed} 张图片未能保存到本地",
                &[("failed", failed.to_string())],
            )
        };
        let dismiss_id = item.id.clone();

        Some(
            h_flex()
                .mt(px(4.))
                .px(px(11.))
                .py(px(7.))
                .rounded(px(10.))
                .bg(p.subtle)
                .border_1()
                .border_color(p.divider)
                .gap(px(8.))
                .items_center()
                .child(icon_el(IconName::CircleAlert, 14., p.text_secondary))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(12.))
                        .text_color(p.text_secondary)
                        .child(message),
                )
                .when_some(item.open_source_url().map(str::to_string), |el, u| {
                    el.child(
                        div()
                            .id("rp:failed-open-source")
                            .flex_shrink_0()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .hover(|s| s.underline())
                            .child(crate::i18n::t("打开原文"))
                            .on_click(super::head_block::reader_head_listener(weak.clone(), move |this, _: &ClickEvent, _, cx| {
                                this.bg.send(Job::OpenUrl(u.clone()));
                                cx.notify();
                            })),
                    )
                })
                .child(
                    div()
                        .id("rp:failed-images-dismiss")
                        .w(px(20.))
                        .h(px(20.))
                        .rounded(px(10.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(alpha_mul(p.text, 0.08)))
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_click(super::head_block::reader_head_listener(weak.clone(), move |this, _: &ClickEvent, _, cx| {
                            if let Some(clip) = &mut this.clip_reader {
                                if let Some(current) = &mut clip.item {
                                    if current.id == dismiss_id {
                                        current.failed_images.clear();
                                        current.failed_images_dismissed = true;
                                    }
                                }
                            }
                            this.bg.send(Job::Patch {
                                id: dismiss_id.clone(),
                                patch: Patch {
                                    clear_failed_images: true,
                                    ..Default::default()
                                },
                            });
                            this.notify_reader_text_view(cx);
                            cx.notify();
                        })),
                ),
        )
    }

}

impl ClipReaderState {
    /// 选中社交图集指定下标（夹紧到合法范围并写回 `social_media_ix`）。
    /// 实际切图时复位长图展开态，新图从顶部预览开始；重复点选当前图保持展开态。
    pub(crate) fn set_social_media_ix(&mut self, target: usize, count: usize) -> usize {
        let next = if count == 0 { 0 } else { target.min(count - 1) };
        if next != self.social_media_ix.min(count.saturating_sub(1)) || count == 0 {
            self.social_deck_expanded = false;
        }
        self.social_media_ix = next;
        next
    }

    /// 按方向步进社交图集下标（不循环，端点饱和；写回 `social_media_ix`）。
    /// 实际切图时复位长图展开态。
    pub(crate) fn step_social_media_ix(&mut self, delta: isize, count: usize) -> usize {
        if count == 0 {
            self.social_media_ix = 0;
            self.social_deck_expanded = false;
            return 0;
        }
        let current = self.social_media_ix.min(count - 1);
        let next = if delta.is_negative() {
            current.saturating_sub(delta.unsigned_abs())
        } else {
            (current + delta as usize).min(count - 1)
        };
        if next != current {
            self.social_deck_expanded = false;
        }
        self.social_media_ix = next;
        next
    }

    /// 设置社交图集长图展开态；返回是否需要把正文滚回图集/图顶（收起时为 true）。
    pub(crate) fn set_social_deck_expanded(&mut self, expanded: bool) -> bool {
        if self.social_deck_expanded == expanded {
            return false;
        }
        self.social_deck_expanded = expanded;
        !expanded
    }
}

#[path = "social_dedup.rs"]
mod dedup;
pub(super) use dedup::should_hide_social_body_image;
#[cfg(test)]
pub(crate) use dedup::hidden_social_body_image_offsets;

#[cfg(test)]
#[path = "../../../tests/unit/ui_reader_social_tests.rs"]
mod tests;
