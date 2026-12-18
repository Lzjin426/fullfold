//! X 与小红书七场景共享阅读 UI：
//! 短帖无重复标题、作者/时间/来源、连续帖与引用标识、多图原序保比例图集、
//! 视频笔记标识、纯文字与缺图提示。
//!
//! 仅基于 `Item` 与正文 Markdown 的真实字段渲染，不改写 `TextView` 源文本，
//! 以保持原文高亮、右侧边注、页内查找、内嵌视频、快照模式与配图入库完全兼容。

use std::collections::HashSet;

use gpui_kit::component::text::markdown_ast::Node;

use crate::image_adopt::{canonical_dest_key, is_local_image_dest};
use crate::palette::inner_border_radius;
use crate::reader_images::{ReaderImageResolver, clickable_image_path};

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SocialKind {
    X,
    Xiaohongshu,
}

impl SocialKind {
    fn label(self) -> String {
        match self {
            Self::X => "X".to_string(),
            Self::Xiaohongshu => crate::i18n::t("小红书").to_string(),
        }
    }

    fn default_monogram(self) -> &'static str {
        match self {
            Self::X => "𝕏",
            Self::Xiaohongshu => "红",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SocialMediaSlot {
    Local { dest: String, index: usize },
    Missing { url: String, index: usize },
}

/// 识别是否属于 X 短帖/连续帖或小红书笔记（排除 X Articles 长文章）。
pub(crate) fn detect_social_kind(item: &Item) -> Option<SocialKind> {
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
    None
}

/// 拆分 `Name (@handle)` 形式的作者字段；若不含合法 handle 则原样返回。
pub(crate) fn split_social_author(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    if let Some(without_end) = trimmed.strip_suffix(')') {
        if let Some(open) = without_end.rfind('(') {
            let inside = without_end[open + 1..].trim();
            let name = without_end[..open].trim();
            if !name.is_empty()
                && inside.starts_with('@')
                && inside.len() > 1
                && !inside.chars().any(char::is_whitespace)
            {
                return (name.to_string(), Some(inside.to_string()));
            }
        }
    }
    (trimmed.to_string(), None)
}

/// 格式化发布时间：若为带时分的 ISO 时间戳保留 `YYYY-MM-DD · HH:MM`，否则沿用日期。
pub(crate) fn format_social_timestamp(raw: Option<&str>) -> Option<String> {
    let value = raw.map(str::trim).filter(|v| !v.is_empty())?;
    let date = clip_source_date(Some(value))?;
    if let Some((_, rest)) = value.split_once(['T', ' ']) {
        let bytes = rest.as_bytes();
        if bytes.len() >= 5
            && bytes[2] == b':'
            && bytes[0].is_ascii_digit()
            && bytes[1].is_ascii_digit()
            && bytes[3].is_ascii_digit()
            && bytes[4].is_ascii_digit()
        {
            return Some(format!("{date} · {}", &rest[..5]));
        }
    }
    Some(date)
}

/// 社交短帖是否隐藏顶部大标题：
/// - X 复用 `should_hide_duplicate_title`；
/// - 小红书无独立标题（空 / 默认占位「小红书笔记」/ 与正文首段前缀重合）时隐藏，独立标题保留。
pub(crate) fn should_hide_social_title(item: &Item, kind: SocialKind, markdown: &str) -> bool {
    match kind {
        SocialKind::X => should_hide_duplicate_title(item, markdown),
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

/// 按正文出现顺序收集本地已存图片与未能保存的远程占位图片。
pub(crate) fn collect_social_media_slots(item: &Item, markdown: &str) -> Vec<SocialMediaSlot> {
    let mut slots = Vec::new();
    let mut seen_local = HashSet::new();
    let mut seen_remote = HashSet::new();
    let mut md_urls = Vec::new();

    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    if let Ok(Ok(root)) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(markdown, &options)
    })) {
        collect_md_images(&root, &mut md_urls);
    }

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

    if slots.is_empty() {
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
        if !trimmed.is_empty() && seen_remote.insert(trimmed.to_string()) {
            let index = slots.len();
            slots.push(SocialMediaSlot::Missing {
                url: trimmed.to_string(),
                index,
            });
        }
    }

    slots
}

/// 非连续帖且 ≥2 张图时默认展开图集；连续帖默认收起以保持图文逐条对应。
pub(crate) fn social_deck_default_open(slot_count: usize, thread_count: Option<usize>) -> bool {
    slot_count >= 2 && thread_count.is_none()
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

    fn social_deck_nav_btn(
        id: &'static str,
        icon: IconName,
        is_left: bool,
        target_ix: usize,
        bg: Hsla,
        hover: Hsla,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut btn = div()
            .id(id).absolute().w(px(30.)).h(px(30.)).rounded(px(15.))
            .bg(bg).hover(move |s| s.bg(hover))
            .flex().items_center().justify_center().cursor_pointer().occlude()
            .child(icon_el(icon, 15., rgb(0xFFFFFF).into()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if let Some(clip) = &mut this.clip_reader {
                    clip.social_media_ix = target_ix;
                }
                cx.notify();
            }));
        btn = if is_left { btn.left(px(8.)) } else { btn.right(px(8.)) };
        btn
    }

    pub(super) fn render_social_header(
        &mut self,
        item: &Item,
        kind: SocialKind,
        markdown: &str,
        slots: &[SocialMediaSlot],
        font_size: f32,
        cx: &mut Context<Self>,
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

        let avatar = div()
            .w(px(36.)).h(px(36.)).rounded(px(18.)).flex_shrink_0()
            .bg(p.subtle).border_1().border_color(p.divider)
            .flex().items_center().justify_center()
            .text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(p.text_secondary)
            .child(monogram);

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
        };

        let mut source_btn = h_flex().id("rp:source-line").flex_shrink_0().h(px(26.)).px(px(9.)).rounded(px(999.))
            .border_1().border_color(p.divider).gap(px(5.)).items_center().text_size(px(12.)).text_color(p.text_secondary)
            .child(mark).child(kind.label());
        if let Some(u) = item.source_url.clone() {
            source_btn = source_btn
                .cursor_pointer()
                .hover(|s| s.bg(p.subtle).text_color(p.text))
                .child(icon_el(IconName::ExternalLink, 11., p.text_tertiary))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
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
        &mut self,
        item: &Item,
        slots: &[SocialMediaSlot],
        cx: &mut Context<Self>,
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
                .when_some(item.source_url.clone(), |el, u| {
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
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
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
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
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
                            cx.notify();
                        })),
                ),
        )
    }

    pub(super) fn render_social_media_deck(
        &mut self,
        item: &Item,
        markdown: &str,
        slots: &[SocialMediaSlot],
        content_w: f32,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let count = slots.len();
        if count < 2 {
            return None;
        }
        let thread_count = detect_thread_count(markdown);
        let (active_ix, is_open, dir, overrides, focused_dest) = {
            let clip = self.clip_reader.as_ref()?;
            let ix = clip.social_media_ix.min(count - 1);
            let open = clip
                .social_deck_open
                .unwrap_or_else(|| social_deck_default_open(count, thread_count));
            (ix, open, clip.dir.clone(), clip.image_overrides.clone(), clip.focused_image_dest.clone())
        };
        let p = self.palette;

        let header = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::tf("图集 · {n} 张", &[("n", count.to_string())])),
            )
            .child(
                div()
                    .id("rp:social-deck-toggle")
                    .px(px(8.))
                    .py(px(2.5))
                    .rounded(px(999.))
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .text_color(p.text_secondary)
                    .hover(|s| s.bg(p.subtle).text_color(p.text))
                    .child(if is_open {
                        crate::i18n::t("收起图集")
                    } else {
                        crate::i18n::t("展开图集")
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let tv = if let Some(clip) = &mut this.clip_reader {
                            clip.social_deck_open = Some(!is_open);
                            clip.tv_state.clone()
                        } else {
                            None
                        };
                        if let Some(tv) = tv {
                            tv.update(cx, |_, cx| cx.notify());
                        }
                        cx.notify();
                    })),
            );

        let mut box_el = v_flex().w_full().mt(px(4.)).gap(px(8.)).child(header);
        if !is_open {
            return Some(box_el);
        }

        let resolver = ReaderImageResolver::new(dir, overrides);
        let stage_h = (content_w * 0.56).clamp(220.0, 360.0);
        let stage_inner_r = inner_border_radius(12.0, 1.0);
        let active_slot = &slots[active_ix];
        let (adopt_state, adopt_pending) = match active_slot {
            SocialMediaSlot::Local { dest, .. } => self
                .clip_reader
                .as_ref()
                .map(|c| (c.image_adopt.status_for(dest).cloned(), c.image_adopt.is_pending(dest)))
                .unwrap_or((None, false)),
            SocialMediaSlot::Missing { .. } => (None, false),
        };

        let stage_body = match active_slot {
            SocialMediaSlot::Local { dest, .. } => {
                let source = resolver.source(dest);
                let dest_click = dest.clone();
                div()
                    .id("rp:social-stage-open")
                    .relative()
                    .size_full()
                    .rounded(px(stage_inner_r))
                    .overflow_hidden()
                    .cursor_pointer()
                    .child(
                        img(source)
                            .absolute()
                            .inset_0()
                            .size_full()
                            .object_fit(ObjectFit::Contain)
                            .rounded(px(stage_inner_r)),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let Some(clip) = this.clip_reader.as_ref() else {
                            return;
                        };
                        let res = ReaderImageResolver::new(
                            clip.dir.clone(),
                            clip.image_overrides.clone(),
                        );
                        let Some(path) = clickable_image_path(&res, &dest_click) else {
                            return;
                        };
                        let ext = std::path::Path::new(&dest_click)
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("");
                        let is_url = path.to_string_lossy().contains("://");
                        if !is_url && crate::media_sniff::is_animated_image_file(&path, ext) {
                            return;
                        }
                        this.open_clean_image_preview(path, &dest_click, cx);
                    }))
                    .into_any_element()
            }
            SocialMediaSlot::Missing { index, .. } => {
                let mut gap = v_flex()
                    .id("rp:social-stage-missing")
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(icon_el(IconName::ImageOff, 24., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_secondary)
                            .child(crate::i18n::tf(
                                "第 {n} 张图片未保存",
                                &[("n", (index + 1).to_string())],
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("已保留原来的位置")),
                    );
                if let Some(u) = item.source_url.clone() {
                    gap = gap.child(
                        div()
                            .id("rp:social-gap-open")
                            .mt(px(2.))
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(999.))
                            .border_1()
                            .border_color(p.divider)
                            .bg(p.canvas)
                            .cursor_pointer()
                            .text_size(px(11.5))
                            .text_color(p.text)
                            .hover(|s| s.bg(p.subtle))
                            .child(crate::i18n::t("打开原文"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.bg.send(Job::OpenUrl(u.clone()));
                                cx.notify();
                            })),
                    );
                }
                gap.into_any_element()
            }
        };

        let active_focused = matches!(
            (active_slot, focused_dest.as_deref()),
            (SocialMediaSlot::Local { dest, .. }, Some(focused))
                if !focused.is_empty() && canonical_dest_key(focused) == canonical_dest_key(dest)
        );
        let nav_bg = alpha_mul(rgb(0x111113).into(), 0.56);
        let nav_hover = alpha_mul(rgb(0x111113).into(), 0.78);
        let mut stage = div()
            .relative().w_full().h(px(stage_h)).rounded(px(12.))
            .bg(p.subtle).border_1()
            .border_color(if active_focused { p.accent } else { p.divider })
            .overflow_hidden()
            .flex().items_center().justify_center()
            .child(stage_body)
            .child(
                div()
                    .absolute().top(px(8.)).right(px(8.)).px(px(8.)).py(px(2.)).rounded(px(999.))
                    .bg(nav_bg).text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(rgb(0xFFFFFF))
                    .child(format!("{} / {}", active_ix + 1, count)),
            );

        if active_ix > 0 {
            stage = stage.child(Self::social_deck_nav_btn(
                "rp:social-deck-prev", IconName::ChevronLeft, true, active_ix - 1, nav_bg, nav_hover, cx,
            ));
        }
        if active_ix + 1 < count {
            stage = stage.child(Self::social_deck_nav_btn(
                "rp:social-deck-next", IconName::ChevronRight, false, active_ix + 1, nav_bg, nav_hover, cx,
            ));
        }

        let mut thumbs = h_flex().w_full().justify_center().gap(px(6.)).flex_wrap();
        for (ix, slot) in slots.iter().enumerate() {
            let is_active = ix == active_ix;
            let r_inner = inner_border_radius(6.0, if is_active { 2.0 } else { 1.0 });
            let tile = div()
                .id(("rp:social-thumb", ix))
                .w(px(48.)).h(px(36.)).rounded(px(6.)).bg(p.subtle).overflow_hidden()
                .flex().items_center().justify_center().cursor_pointer()
                .when(is_active, |s| {
                    s.border_2()
                        .border_color(if active_focused { p.accent } else { p.text })
                })
                .when(!is_active, |s| {
                    s.border_1().border_color(p.divider).opacity(0.72).hover(|h| h.opacity(1.0))
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(clip) = &mut this.clip_reader {
                        clip.social_media_ix = ix;
                    }
                    cx.notify();
                }))
                .child(match slot {
                    SocialMediaSlot::Local { dest, .. } => img(resolver.source(dest))
                        .size_full().object_fit(ObjectFit::Cover).rounded(px(r_inner))
                        .into_any_element(),
                    SocialMediaSlot::Missing { .. } => {
                        icon_el(IconName::ImageOff, 14., p.text_tertiary).into_any_element()
                    }
                });
            thumbs = thumbs.child(tile);
        }

        let footer = match active_slot {
            SocialMediaSlot::Local { dest, .. } => {
                let in_gallery = matches!(adopt_state, Some(crate::api::ArticleImageState::InGallery { .. }));
                let label = if adopt_pending {
                    crate::i18n::t("加入中…")
                } else {
                    crate::image_adopt::adopt_entry_label(adopt_state.as_ref())
                };
                let article_id = item.id.clone();
                let dest_adopt = dest.clone();
                let btn = div()
                    .id("rp:social-adopt-btn")
                    .px(px(10.)).py(px(3.)).rounded(px(999.)).border_1()
                    .border_color(if in_gallery { p.text_tertiary } else { p.divider })
                    .bg(if in_gallery { p.subtle } else { p.canvas })
                    .text_size(px(11.5)).text_color(if in_gallery { p.text } else { p.text_secondary })
                    .when(!adopt_pending, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(p.subtle).text_color(p.text))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.request_adopt_article_image(article_id.clone(), dest_adopt.clone(), cx);
                            }))
                    })
                    .child(label);
                h_flex().w_full().items_center().justify_between()
                    .child(div().text_size(px(11.)).text_color(p.text_tertiary).child(crate::i18n::t("点击主图查看大图")))
                    .child(btn)
            }
            SocialMediaSlot::Missing { .. } => h_flex().w_full().items_center().justify_between()
                .child(div().text_size(px(11.)).text_color(p.text_tertiary).child(crate::i18n::t("该图片未保存到本地")))
                .child(
                    div().id("rp:social-adopt-disabled").px(px(10.)).py(px(3.)).rounded(px(999.))
                        .border_1().border_color(p.divider).bg(p.subtle).opacity(0.45).cursor_default()
                        .text_size(px(11.5)).text_color(p.text_tertiary).child(crate::i18n::t("缺图不可加入")),
                ),
        };
        box_el = box_el.child(stage).child(thumbs).child(footer);
        Some(box_el)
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
