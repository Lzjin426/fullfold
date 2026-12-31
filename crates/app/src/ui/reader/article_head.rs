//! 纯净阅读文章头部：标题、byline 元信息、来源胶囊、提示条与多视频下载入口。
//!
//! 头部作为正文 `TextView` 滚动流首块渲染（见 `head_block.rs`），随正文一起
//! 上下滚动，不再吸顶固定；模板正文则由模板滚动容器自己包住同一份头部。

use crate::palette::{Palette, RADIUS_CHIP, RADIUS_PILL, alpha_mul};
use crate::ui::metrics::{SPACE_12, SPACE_4, SPACE_8, TEXT_CAPTION};

use super::*;
use super::head_block::reader_head_listener;

/// 普通文章 byline 左侧文案三段：作者、简洁日期、阅读/视频时长。
pub(crate) fn article_meta_parts(
    item: &Item,
) -> (Option<String>, Option<String>, Option<String>) {
    let author = item
        .author
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let date = clip_source_date(item.published_at.as_deref()).or_else(|| {
        item.chat.as_ref().and_then(|chat| {
            let ts = if !chat.captured_at.trim().is_empty() {
                Some(chat.captured_at.as_str())
            } else if !chat.updated_at.trim().is_empty() {
                Some(chat.updated_at.as_str())
            } else {
                None
            };
            clip_source_date(ts)
        })
    });
    let time = if item.duration_ms > 0 && !item.effective_videos().is_empty() {
        format_duration_cn(item.duration_ms)
    } else if item.reading_min > 0 {
        Some(crate::i18n::tf(
            "{} 分钟",
            &[("0", format!("{}", item.reading_min))],
        ))
    } else {
        None
    };
    (author, date, time)
}

/// 标题区三模式展示计划：`(主标题, 副标题译文)`。
/// 原文模式绝不显示标题译文；双语主标题原文 + 副标题译文；仅译文主标题用译文（缺失时回退原文）。
pub(crate) fn article_title_display_plan(
    mode: fullfold_core::translate::TranslationMode,
    title: &str,
    title_translation: Option<&str>,
) -> (String, Option<String>) {
    use fullfold_core::translate::TranslationMode;
    let translated = title_translation
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    match mode {
        TranslationMode::Original => (title.to_string(), None),
        TranslationMode::Bilingual => (title.to_string(), translated),
        TranslationMode::TranslationOnly => (
            translated.unwrap_or_else(|| title.to_string()),
            None,
        ),
    }
}

/// 标题字号：随用户正文字号等比放大并收在 24–30px，长标题折行稳定。
pub(crate) fn article_title_px(body_px: f32) -> f32 {
    (body_px * 1.9).clamp(24.0, 30.0).round()
}

impl AppView {
    /// 普通文章 / 短帖共用的元信息行：左侧作者·日期·时长，右侧来源胶囊。
    fn render_article_meta_row(
        &self,
        item: &Item,
        p: Palette,
        weak: WeakEntity<AppView>,
    ) -> Option<Stateful<Div>> {
        let (author, date, time) = article_meta_parts(item);
        let capsule = clip_source_site(item.source_url.as_deref())
            .zip(item.open_source_url().map(str::to_string));
        let tr_status = self.translation_meta_status();
        if author.is_none() && date.is_none() && time.is_none() && capsule.is_none() && tr_status.is_none() {
            return None;
        }
        let dot_color = alpha_mul(p.border, 0.85);
        let push_dot = |parts: &mut Vec<AnyElement>| {
            parts.push(
                div()
                    .w(px(3.))
                    .h(px(3.))
                    .flex_shrink_0()
                    .rounded(px(1.5))
                    .bg(dot_color)
                    .into_any_element(),
            );
        };
        let mut left_parts: Vec<AnyElement> = Vec::new();
        if let Some(chat) = item.chat.as_ref() {
            let (platform, model, rounds) = crate::ui::reader_chat::meta_parts(chat);
            if !platform.is_empty() {
                left_parts.push(
                    div()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(RADIUS_CHIP))
                        .bg(alpha_mul(p.subtle, 0.9))
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_secondary)
                        .child(platform)
                        .into_any_element(),
                );
            }
            if let Some(model) = model {
                if !left_parts.is_empty() {
                    push_dot(&mut left_parts);
                }
                left_parts.push(
                    div()
                        .min_w(px(0.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_secondary)
                        .child(model)
                        .into_any_element(),
                );
            }
            if let Some(rounds) = rounds {
                if !left_parts.is_empty() {
                    push_dot(&mut left_parts);
                }
                left_parts.push(
                    div()
                        .min_w(px(0.))
                        .text_color(p.text_tertiary)
                        .child(rounds)
                        .into_any_element(),
                );
            }
        }
        if let Some(author) = author {
            left_parts.push(
                div()
                    .min_w(px(0.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_secondary)
                    .child(author)
                    .into_any_element(),
            );
        }
        if let Some(date) = date {
            if !left_parts.is_empty() {
                push_dot(&mut left_parts);
            }
            left_parts.push(
                div()
                    .min_w(px(0.))
                    .text_color(p.text_tertiary)
                    .child(date)
                    .into_any_element(),
            );
        }
        if let Some(time) = time {
            if !left_parts.is_empty() {
                push_dot(&mut left_parts);
            }
            left_parts.push(
                div()
                    .min_w(px(0.))
                    .text_color(p.text_tertiary)
                    .child(time)
                    .into_any_element(),
            );
        }

        let mut row = h_flex()
            .id("rp:meta-row")
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(SPACE_12))
            .flex_wrap()
            .mt(px(SPACE_8));
        if left_parts.is_empty() {
            row = row.child(div().flex_1());
        } else {
            row = row.child(
                h_flex()
                    .min_w(px(0.))
                    .flex_1()
                    .flex_wrap()
                    .items_center()
                    .gap(px(SPACE_8))
                    .text_size(px(TEXT_CAPTION))
                    .line_height(relative(1.6))
                    .text_color(p.text_tertiary)
                    .children(left_parts),
            );
        }
        if let Some((label, url)) = capsule {
            let mut btn = h_flex()
                .id("rp:source-capsule")
                .flex_shrink_0()
                .h(px(24.))
                .px(px(10.))
                .rounded(px(RADIUS_PILL))
                .border_1()
                .border_color(p.divider)
                .bg(alpha_mul(p.subtle, 0.8))
                .gap(px(5.))
                .items_center()
                .cursor_pointer()
                .text_size(px(11.5))
                .line_height(relative(1.2))
                .text_color(p.text_secondary)
                .hover(|s| s.bg(p.hover).text_color(p.text))
                .child(
                    div()
                        .min_w(px(0.))
                        .max_w(px(180.))
                        .text_ellipsis()
                        .child(label),
                )
                .child(icon_el(IconName::ExternalLink, 11.5, p.text_tertiary));
            btn = btn.on_click(reader_head_listener(weak, move |this, _: &ClickEvent, _, cx| {
                this.bg.send(Job::OpenUrl(url.clone()));
                cx.notify();
            }));
            row = row.child(btn);
        }
        if let Some(status) = tr_status {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.5))
                    .line_height(relative(1.4))
                    .text_color(p.text_tertiary)
                    .child(status),
            );
        }
        Some(row)
    }

    /// 渲染当前文章头部；由 `head_block::ReaderHeadPlugin` 在正文滚动流首块调用，
    /// 模板正文则作为滚动容器首子节点复用同一份实现。
    pub(crate) fn render_article_head(
        &self,
        item: &Item,
        weak: WeakEntity<AppView>,
    ) -> Div {
        let p = self.palette;
        let font_size = fullfold_core::config::typography::clamp_reader_font_size(
            self.settings.reader_font_size,
        ) as f32;
        let md_for_head = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.markdown.clone())
            .unwrap_or_default();
        let social_kind = social::detect_social_kind_in(item, &md_for_head);
        let social_md = social_kind.map(|_| md_for_head.clone());
        let hide_dup_title = match (social_kind, social_md.as_deref()) {
            (Some(kind), Some(md)) => social::should_hide_social_title(item, kind, md),
            _ => should_hide_duplicate_title(item, &md_for_head),
        };
        let source_url_for_click = item.open_source_url().map(str::to_string);
        let failed_count = item.failed_images.len();
        let dir = self.clip_reader.as_ref().and_then(|c| c.dir.clone());

        let mut head_box = v_flex()
            .w_full()
            .pt(px(if hide_dup_title { 16. } else { 32. }))
            .pb(px(SPACE_4))
            .gap(px(SPACE_8))
            .flex_shrink_0();

        if let (Some(kind), Some(md)) = (social_kind, social_md.as_deref()) {
            let slots = social::collect_social_media_slots(item, md);
            let header = self.render_social_header(item, kind, md, &slots, font_size, weak.clone());
            head_box = head_box.child(header);
            if let Some(banner) = self.render_social_missing_banner(item, &slots, weak.clone()) {
                head_box = head_box.child(banner);
            }
        } else {
            let tr_state = &self.translation.reader;
            let same_clip = self
                .clip_reader
                .as_ref()
                .is_some_and(|c| c.id == item.id);
            let mode = if same_clip {
                tr_state.mode
            } else {
                fullfold_core::translate::TranslationMode::Original
            };
            let title_tr = same_clip
                .then(|| tr_state.title_translation())
                .flatten()
                .map(str::to_string)
                .filter(|_| mode != fullfold_core::translate::TranslationMode::Original);
            let title_failed = same_clip
                && mode != fullfold_core::translate::TranslationMode::Original
                && tr_state.title_failed.is_some();
            let (primary_title, secondary_title) = article_title_display_plan(
                mode,
                &item.title,
                title_tr.as_deref(),
            );
            if !hide_dup_title {
                head_box = head_box.child(
                    div()
                        .w_full()
                        .text_size(px(article_title_px(font_size)))
                        .line_height(relative(1.25))
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.text)
                        .child(primary_title),
                );
                if let Some(secondary) = secondary_title {
                    head_box = head_box.child(
                        div()
                            .w_full()
                            .mt(px(2.))
                            .text_size(px((article_title_px(font_size) * 0.62).clamp(15., 19.)))
                            .line_height(relative(1.4))
                            .font_weight(FontWeight::LIGHT)
                            .text_color(p.text_secondary)
                            .child(secondary),
                    );
                }
            }
            if title_failed {
                let weak_head = weak.clone();
                head_box = head_box.child(
                    div()
                        .id("rp:title-tr-retry")
                        .mt(px(2.))
                        .text_size(px(11.5))
                        .line_height(relative(1.4))
                        .text_color(p.text_secondary)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .child(crate::i18n::t("译题失败 · 重试"))
                        .on_click(reader_head_listener(
                            weak_head,
                            move |this, _: &ClickEvent, _, cx| {
                                this.translation_retry_block(
                                    fullfold_core::translate::TITLE_BLOCK_ID.to_string(),
                                    cx,
                                );
                            },
                        )),
                );
            }
            if let Some(meta_row) = self.render_article_meta_row(item, p, weak.clone()) {
                head_box = head_box.child(meta_row);
            }
        }

        if social_kind.is_none() && failed_count > 0 && !item.failed_images_dismissed {
            let dismiss_id = item.id.clone();
            head_box = head_box.child(
                h_flex()
                    .mt(px(SPACE_4))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(crate::palette::warning_soft(p.is_dark))
                    .gap(px(6.))
                    .items_center()
                    .child(div().text_size(px(11.5)).text_color(crate::palette::warning_fg(p.is_dark)).child(
                        crate::i18n::tf(
                            "提示：有 {failed_count} 张外链图片没能保存到本地（正文以占位图显示）",
                            &[("failed_count", format!("{}", failed_count))],
                        ),
                    ))
                    .child({
                        let mut link = div()
                            .id("rp:failed-open-source")
                            .flex_shrink_0()
                            .cursor_pointer()
                            .text_size(px(11.5))
                            .text_color(crate::palette::warning_link(p.is_dark))
                            .hover(|s| s.underline());
                        if let Some(u) = source_url_for_click.clone() {
                            link = link.child(crate::i18n::t("打开原文")).on_click(
                                reader_head_listener(weak.clone(), move |this, _: &ClickEvent, _, cx| {
                                    this.bg.send(Job::OpenUrl(u.clone()));
                                    cx.notify();
                                }),
                            );
                        }
                        link
                    })
                    .child(
                        div()
                            .id("rp:failed-images-dismiss")
                            .ml(px(2.))
                            .w(px(18.))
                            .h(px(18.))
                            .rounded(px(RADIUS_PILL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(crate::palette::warning_hover(p.is_dark)))
                            .child(icon_el(IconName::X, 10., crate::palette::warning_fg(p.is_dark)))
                            .on_click(reader_head_listener(
                                weak.clone(),
                                move |this, _: &ClickEvent, _, cx| {
                                    // 立即从当前界面收起提示条，并持久记住用户已关闭。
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
                                },
                            )),
                    ),
            );
        }

        // 单帖多视频：存在 ≥2 条视频且尚有未下载视频时，在抬头下方提供极简「一键下载本帖全部视频」入口。
        let videos = item.effective_videos();
        if videos.len() >= 2 {
            let clip_video = self.clip_reader.as_ref().and_then(|c| c.video.as_ref());
            let pending_count = videos
                .iter()
                .filter(|v| {
                    crate::ui::reader_video::resolve_playable_video_file(
                        dir.as_deref(),
                        item,
                        v,
                        clip_video,
                    )
                    .is_none()
                })
                .count();
            if pending_count > 0 {
                head_box = head_box.child(
                    h_flex()
                        .mt(px(SPACE_4))
                        .items_center()
                        .justify_between()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(crate::palette::RADIUS_CONTROL))
                        .bg(p.subtle)
                        .border_1()
                        .border_color(p.divider)
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .child(crate::i18n::tf(
                                    "本帖包含 {total} 个视频（{pending} 个尚未存本地）",
                                    &[
                                        ("total", videos.len().to_string()),
                                        ("pending", pending_count.to_string()),
                                    ],
                                )),
                        )
                        .child(
                            div()
                                .id("rp:video-dl-all")
                                .h(px(24.))
                                .px(px(10.))
                                .rounded(px(crate::palette::RADIUS_CHIP))
                                .bg(p.text)
                                .hover(|s| s.opacity(0.88))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.canvas)
                                .child(crate::i18n::t("一键下载全部视频"))
                                .on_click(reader_head_listener(
                                    weak.clone(),
                                    |this, _: &ClickEvent, _, cx| {
                                        this.download_all_videos_in_current_clip(cx);
                                    },
                                )),
                        ),
                );
            }
        }

        // Quiet 提示条：默认隐藏；双向同步关闭时恒不渲染，开启后也只在失联 / 推送失败 / 有新改动时浮出。
        if let Some(banner) = self.render_quiet_banner(item, weak.clone()) {
            head_box = head_box.child(banner);
        }

        #[cfg(feature = "devtools")]
        {
            head_box = head_box.child(crate::devtools::content_width_probe(
                self.devtools_hub.rects.reader_article_col.clone(),
            ));
        }

        // 头部与正文分隔：留白 + 极淡分割线，避免标题/元信息与正文首段混作一团。
        head_box = head_box.child(
            div()
                .w_full()
                .mt(px(SPACE_12))
                .h(px(1.))
                .bg(alpha_mul(p.divider, 0.55)),
        );

        // 首屏头部（标题 / 作者区）真实高度探针：供目录先收紧间距、再按需下移避让。
        if let Some(slot) = self.clip_reader.as_ref().map(|clip| clip.toc_head_h.clone()) {
            head_box = head_box
                .relative()
                .child(super::toc::toc_height_probe(slot, weak.clone()));
        }

        head_box
    }
}
