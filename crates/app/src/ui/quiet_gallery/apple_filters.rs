//! iCloud 照片相簿计数与「已导入」筛选提示；筛选菜单本体在 `apple_header.rs`。

use std::collections::HashSet;

use fullfold_core::apple_photos::ApplePhotoAlbum;

use super::*;
use crate::GRID_PAD_X;

/// 计算指定相簿在当前平铺视图中的可见条目数（严格与 `flat` 求交，避免 `Limited` 越界计数）。
pub(crate) fn apple_album_visible_count(album: &ApplePhotoAlbum, visible_ids: &HashSet<&str>) -> usize {
    album
        .asset_ids
        .iter()
        .filter(|id| visible_ids.contains(id.as_str()))
        .count()
}

impl AppView {
    /// 「已导入」状态提示条：查询失败时展示可重试错误（绝不伪装成空白），正常时提示历史无标识条目。
    pub(super) fn render_apple_imported_hint(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        if let Some(err) = &self.quiet.apple.imported_error {
            return h_flex().w_full().items_center().gap(px(8.)).p(px(8.)).rounded(px(8.))
                .bg(p.subtle).border_1().border_color(p.danger)
                .child(icon_el(IconName::TriangleAlert, 13., p.danger))
                .child(
                    div().flex_1().min_w(px(0.)).text_size(px(11.5)).text_color(p.danger)
                        .child(crate::i18n::tf("读取已导入状态失败：{e}", &[("e", err.clone())])),
                )
                .child(
                    div().id("apple:imported:retry").h(px(24.)).px(px(9.)).rounded(px(6.))
                        .bg(p.raised).border_1().border_color(p.divider).cursor_pointer()
                        .flex().items_center().text_size(px(11.5)).text_color(p.text_secondary)
                        .hover(|h| h.bg(p.hover).text_color(p.text))
                        .child(crate::i18n::t("重试"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.request_apple_imported_ids();
                            cx.notify();
                        })),
                );
        }
        h_flex().w_full().items_center().gap(px(6.)).px(px(GRID_PAD_X)).py(px(4.))
            .child(icon_el(IconName::Info, 12., p.text_tertiary))
            .child(
                div().text_size(px(11.5)).text_color(p.text_tertiary).child(crate::i18n::t(
                    "仅识别带 iCloud 照片来源记录的条目；此前导入的历史条目不含来源标识，无法自动归入。",
                )),
            )
    }
}
