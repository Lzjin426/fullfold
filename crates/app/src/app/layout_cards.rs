//! 剪藏卡片高度模型（供列表布局与译题行共用）。

use crate::*;

impl AppView {
    pub(crate) fn clip_card_base_height(item: &ItemSummary, avail_w: f32) -> f32 {
        // 视频卡片始终渲染封面区（无封面时给占位与状态徽章）；带视频的网页文章
        // 与纯视频卡片同构（列表用 platform 判定渲染下载徽章），高度模型必须一致。
        let video_like = item.kind == ItemKind::Video
            || (item.kind == ItemKind::Article && item.platform.is_some());
        if item.has_cover || video_like {
            Self::clip_cover_h(avail_w) + 64.0
        } else if item
            .excerpt
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
        {
            92.0
        } else {
            60.0
        }
    }
}
