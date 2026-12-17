//! 外部搜索结果单选的只读信息栏：复用主图库信息栏版式，只展示信息与安全跳转入口，
//! 绝不提供内部复制/导出/删除/改写操作。

use super::*;
use crate::api::ItemSummary;
use crate::palette::inner_border_radius;
use crate::ui::skeleton;

impl AppView {
    /// 当前单选为外部只读搜索结果时返回对应的只读信息栏列。
    pub(super) fn selected_external_inspector_col(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let summary = crate::state::external_search::selected_external_item(
            &self.collection.items,
            &self.collection.selection,
        )
        .cloned()?;
        Some(self.render_external_result_inspector_col(&summary, window, cx))
    }

    pub(super) fn render_external_result_inspector_col(
        &mut self,
        summary: &ItemSummary,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let mut col = self.inspector_scroll_column();
        let Some(origin) = summary.origin.clone() else {
            return col;
        };
        let thumb = self.external_thumb_for(summary, 1024);
        let mut preview = div()
            .id("insp:ext:preview")
            .relative()
            .w_full()
            .h(px(184.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .overflow_hidden()
            .border_1()
            .border_color(p.card_border)
            .cursor_pointer()
            .when(thumb.is_none(), |d| d.bg(skeleton::skeleton_base(&p)))
            .on_click(cx.listener({
                let origin = origin.clone();
                move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_external_result(&origin, window, cx);
                }
            }));
        if let Some(path) = thumb {
            preview = preview.child(
                asset_img(path.as_path())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(px(inner_border_radius(
                        crate::palette::RADIUS_CARD,
                        1.0,
                    )))
                    .object_fit(ObjectFit::Contain)
                    .image_cache(&self.library.image_cache),
            );
        }
        col = col.child(preview);
        col = col.child(
            div()
                .min_w(px(0.))
                .text_size(px(metrics::TEXT_TITLE_M))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(relative(metrics::LH_OBJECT))
                .text_color(p.text)
                .child(summary.title.clone()),
        );
        let dims = if summary.width > 0 && summary.height > 0 {
            format!("{} × {} px", summary.width, summary.height)
        } else {
            crate::i18n::t("尺寸未知").to_string()
        };
        col = col.child(self.detail_row(crate::i18n::t("尺寸"), dims));
        col = col.child(self.detail_row(
            crate::i18n::t("大小"),
            if summary.bytes > 0 {
                fmt_size(summary.bytes)
            } else {
                "—".to_string()
            },
        ));
        col = col.child(self.detail_row(
            crate::i18n::t("来源"),
            crate::state::external_search::source_badge(&origin),
        ));
        col = col.child(self.detail_row(
            crate::i18n::t("文件夹"),
            if origin.folder.is_empty() {
                "—".to_string()
            } else {
                origin.folder.clone()
            },
        ));
        let mut abs = origin.root.clone();
        for segment in origin.rel.split('/') {
            if !segment.is_empty() {
                abs.push(segment);
            }
        }
        col = col.child(self.detail_row(
            crate::i18n::t("本地路径"),
            abs.display().to_string(),
        ));
        let tags = if summary.tags.is_empty() {
            crate::i18n::t("无标签").to_string()
        } else {
            summary
                .tags
                .iter()
                .map(|tag| format!("#{tag}"))
                .collect::<Vec<_>>()
                .join("  ")
        };
        col = col.child(self.detail_row(crate::i18n::t("标签"), tags));
        col
    }
}
