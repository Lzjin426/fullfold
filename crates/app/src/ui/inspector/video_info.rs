//! 视频条目的详情卡片：时长 / 平台 / 下载状态。

use super::*;

impl AppView {
    pub(super) fn render_video_info_section(
        &self,
        item: &crate::api::Item,
        p: &crate::palette::Palette,
        downloaded: bool,
    ) -> Div {
        // 视频条目：时长 / 平台 / 下载状态，不画尺寸与 EXIF 之类图片字段。
        let platform = item
            .source_url
            .as_deref()
            .and_then(fullfold_core::video::detect_platform)
            .and_then(|platform| {
                fullfold_core::sites::video_platform_display_name(&platform)
            })
            .map(str::to_string);
        let duration = if item.duration_ms > 0 {
            let total = item.duration_ms / 1000;
            format!("{:02}:{:02}", total / 60, total % 60)
        } else {
            crate::i18n::t("未知").to_string()
        };
        let mut info_card = v_flex()
            .w_full()
            .p(px(12.))
            .gap(px(metrics::SPACE_8))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.card_border)
            .child(self.detail_row(crate::i18n::t("类型"), crate::i18n::t("视频").into()))
            .child(self.detail_row(
                crate::i18n::t("下载状态"),
                if downloaded {
                    crate::i18n::t("已下载，可离线播放").into()
                } else {
                    crate::i18n::t("未下载").into()
                },
            ))
            .child(self.detail_row(crate::i18n::t("时长"), duration));
        if let Some(platform) = platform {
            info_card = info_card.child(self.detail_row(crate::i18n::t("平台"), platform));
        }
        if downloaded && item.kind == ItemKind::Video {
            info_card = info_card.child(self.detail_row(crate::i18n::t("文件大小"), fmt_size(item.bytes)));
        } else if let Some(expected) = item.expected_bytes.filter(|bytes| *bytes > 0) {
            info_card = info_card.child(self.detail_row(
                crate::i18n::t("预计大小"),
                crate::i18n::tf("约 {}", &[("0", format!("{}", fmt_size(expected)))]),
            ));
        }
        info_card = info_card.child(self.detail_row(crate::i18n::t("添加于"), fmt_datetime_cn(item.added_at)));
            v_flex()
                .mt(px(metrics::SPACE_4))
                .gap(px(metrics::SPACE_8))
                .child(section_label(crate::i18n::t("视频信息"), p))
                .child(info_card)
    }
}
