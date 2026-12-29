//! 剪藏卡片高度模型（供列表布局与译题行共用）。

use crate::ui::metrics;
use crate::*;

impl AppView {
    pub(crate) const EXCERPT_LINE_H: f32 = metrics::SPACE_16;

    // 两行标题、来源行、上下内边距、底行间距和两侧描边。摘要独占剩余的完整行。
    fn text_card_height(lines: usize) -> f32 {
        let title = (metrics::TEXT_BODY * metrics::LH_TITLE).ceil() * 2.;
        let footer = (metrics::TEXT_BADGE * metrics::LH_CAPTION).ceil();
        let base = title + footer + metrics::SPACE_4 * 3. + 2.;
        if lines == 0 {
            base
        } else {
            // 译题行的原有高度增量为 16px，保留 1px 供行高取整。
            base + metrics::SPACE_2 + 1. + lines as f32 * Self::EXCERPT_LINE_H
        }
    }

    pub(crate) fn fitting_excerpt_lines(avail_w: f32, height: f32) -> usize {
        (1..=Self::clip_excerpt_lines(avail_w))
            .rev()
            .find(|&lines| Self::text_card_height(lines) <= height)
            .unwrap_or(0)
    }

    pub(crate) fn clip_card_base_height(item: &ItemSummary, avail_w: f32) -> f32 {
        // 视频卡片始终渲染封面区（无封面时给占位与状态徽章）；带视频的网页文章
        // 与纯视频卡片同构（列表用 platform 判定渲染下载徽章），高度模型必须一致。
        let video_like = item.kind == ItemKind::Video
            || (item.kind == ItemKind::Article && item.platform.is_some());
        if item.has_cover || video_like {
            Self::clip_cover_h(avail_w) + 64.0
        } else if Self::clip_excerpt(item).is_some() {
            Self::text_card_height(Self::clip_excerpt_lines(avail_w))
        } else {
            Self::text_card_height(0)
        }
    }

    // 与列表布局的可用列宽同源，窄于默认栏时给摘要留一整行，避免只露半行。
    pub(crate) fn clip_excerpt_lines(avail_w: f32) -> usize {
        let default_width = CLIP_FEED_W - CLIP_PAD_X * 2.0 - CLIP_CARD_EDGE_GUTTER;
        if avail_w < default_width { 1 } else { 2 }
    }

    pub(crate) fn clip_excerpt(item: &ItemSummary) -> Option<&str> {
        card_excerpt(
            &item.title,
            item.excerpt.as_deref()?,
            item.source_url.as_deref(),
        )
    }
}

fn card_excerpt<'a>(title: &str, text: &'a str, url: Option<&str>) -> Option<&'a str> {
    let text = text.trim();
    let title = title.trim();
    if text.is_empty() {
        return None;
    }
    if site_name(url).as_deref() != Some("X") {
        return Some(text);
    }
    if title.starts_with(text) {
        return None;
    }
    let rest = text.strip_prefix(title).unwrap_or(text).trim_start();
    (!rest.is_empty()).then_some(rest)
}

#[cfg(test)]
mod tests {
    use super::{AppView, card_excerpt};

    #[::core::prelude::v1::test]
    fn excerpt_only_uses_whole_lines_with_room_for_footer() {
        let one = AppView::text_card_height(1);
        let two = AppView::text_card_height(2);
        assert_eq!(two - one, AppView::EXCERPT_LINE_H);
        assert_eq!(AppView::fitting_excerpt_lines(230., two), 1);
        assert_eq!(AppView::fitting_excerpt_lines(360., two), 2);
        assert_eq!(AppView::fitting_excerpt_lines(360., two - 0.5), 1);
        assert_eq!(AppView::fitting_excerpt_lines(230., one), 1);
        assert_eq!(AppView::fitting_excerpt_lines(230., one - 0.5), 0);
    }

    #[::core::prelude::v1::test]
    fn x_post_card_excerpt_continues_after_title() {
        assert_eq!(super::AppView::clip_excerpt_lines(200.), 1);
        assert_eq!(super::AppView::clip_excerpt_lines(360.), 2);
        let url = Some("https://x.com/alice/status/123");
        assert_eq!(
            card_excerpt("首句。", "首句。\n\n下文。", url),
            Some("下文。")
        );
        assert_eq!(card_excerpt("首句。", "首句。", url), None);
        assert_eq!(card_excerpt("长句。", "长句", url), None);
        assert_eq!(card_excerpt("标题", "独立摘要", url), Some("独立摘要"));
        assert_eq!(card_excerpt("标题", "标题", None), Some("标题"));
    }
}
