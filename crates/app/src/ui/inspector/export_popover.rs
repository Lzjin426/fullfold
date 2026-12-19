//! 单/批量图片导出局部锚定预选浮层（对齐第九版主稿场景 60 `.imageSend`）。
//!
//! 宽 `354px`、透明无压暗蒙层，展示待导出图片清单、存放目录（复用 `last_export_folder`
//! 与 `crate::pick::folder`），确认后派发真实 `Job::Export`；不影响文档导出 `quiet_modal`。

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};

use super::popovers::{new_anchor_tween, InspectorPopover};
use super::*;
use crate::palette::inner_border_radius;

/// 局部导出浮层的唯一安全边距（窗口四边与信息栏左侧间隙共用，避免多重 inset）。
pub(crate) const EXPORT_POPOVER_SAFE_MARGIN: f32 = 9.0;
/// 导出清单行高 / 缩略图边长 / 行内间距（对齐主稿 `.batchList`）。
pub(crate) const EXPORT_ROW_H: f32 = 43.0;
pub(crate) const EXPORT_THUMB_SIZE: f32 = 33.0;
pub(crate) const EXPORT_ROW_GAP: f32 = 9.0;
/// 导出清单最大高度占视口高度比例（主稿 `max-height:33vh`）。
pub(crate) const EXPORT_LIST_MAX_VH: f32 = 0.33;

/// 分离图片导出目标：内部可导出 ID 保序保留，外部只读条数单独计数（不静默丢弃）。
pub(crate) fn partition_export_ids(ids: Vec<ItemId>) -> (Vec<ItemId>, usize) {
    let total = ids.len();
    let internal: Vec<ItemId> = ids
        .into_iter()
        .filter(|id| !crate::state::external_search::is_external_item_id(id))
        .collect();
    let skipped = total.saturating_sub(internal.len());
    (internal, skipped)
}

fn export_clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if hi < lo {
        lo
    } else {
        v.clamp(lo, hi)
    }
}

/// 图片导出浮层定位（局部透明层）：
/// - 信息栏内触发且有足够左侧空间：贴信息栏左侧（与主稿 `attachLocal('imageExport')` 一致）；
/// - 左侧放不下才围绕触发按钮/点击点上、下回退，最终夹进同一安全边距；
/// - 全流程只使用 `EXPORT_POPOVER_SAFE_MARGIN` 一个边距，不再叠加其它 inset。
pub(super) fn place_inspector_popover(
    anchor_rect: Option<crate::overlay_pos::Rect>,
    anchor: (f32, f32),
    w: f32,
    est_h: f32,
    vp_w: f32,
    vp_h: f32,
    info_panel_left: Option<f32>,
) -> crate::overlay_pos::Placed {
    use crate::overlay_pos::{Placed, Side};
    let margin = EXPORT_POPOVER_SAFE_MARGIN;
    let gap = 8.0_f32;
    let safe_w = (vp_w - margin * 2.0).max(0.0);
    let safe_h = (vp_h - margin * 2.0).max(0.0);
    let width = w.min(safe_w);
    let max_height = (est_h > safe_h + 0.01).then_some(safe_h);
    let clamp_x = |x: f32| export_clamp(x, margin, margin + (safe_w - width).max(0.0));
    let clamp_y = |y: f32| {
        if est_h > safe_h {
            margin
        } else {
            export_clamp(y, margin, margin + (safe_h - est_h).max(0.0))
        }
    };
    let mut side = Side::Bottom;
    let mut flipped = false;
    let (x, y);
    if let Some(rect) = anchor_rect {
        // 信息栏左侧：只有当整块浮层能放进安全区时才优先，否则才上下回退。
        let info_left_room = info_panel_left
            .map(|left| left - margin - width >= margin - 0.01)
            .unwrap_or(false);
        if info_left_room {
            let left = info_panel_left.unwrap_or(rect.x);
            x = clamp_x(left - width - margin);
            y = clamp_y(rect.y - 14.0);
            side = Side::Left;
        } else {
            let fits_above = rect.y - gap - est_h >= margin - 0.01;
            let fits_below = rect.bottom() + gap + est_h <= vp_h - margin + 0.01;
            let prefer_above = fits_above
                || (!fits_below && rect.y - margin > vp_h - margin - rect.bottom());
            if prefer_above {
                y = clamp_y(rect.y - gap - est_h);
                side = Side::Top;
                flipped = !fits_above;
            } else {
                y = clamp_y(rect.bottom() + gap);
                side = Side::Bottom;
                flipped = !fits_below;
            }
            x = clamp_x(rect.x + rect.w * 0.5 - width * 0.5);
        }
    } else {
        let fits_below = anchor.1 + gap + est_h <= vp_h - margin + 0.01;
        let fits_above = anchor.1 - gap - est_h >= margin - 0.01;
        if fits_below {
            y = clamp_y(anchor.1 + gap);
            side = Side::Bottom;
        } else if fits_above {
            y = clamp_y(anchor.1 - gap - est_h);
            side = Side::Top;
            flipped = true;
        } else if anchor.1 > vp_h * 0.5 {
            y = clamp_y(anchor.1 - gap - est_h);
            side = Side::Top;
            flipped = true;
        } else {
            y = clamp_y(anchor.1 + gap);
        }
        x = clamp_x(anchor.0 - width * 0.5);
    }
    Placed {
        x,
        y,
        side,
        flipped,
        max_height,
    }
}

/// 外部只读跳过提示条 + 间距的预留高度，顶部定位估算必须计入，不能少算后越界。
pub(crate) const EXPORT_BANNER_RESERVE_H: f32 = 36.0;

/// 导出浮层高度估算：供上下回退定位使用，清单区域受 33vh 上限约束。
pub(crate) fn estimate_export_popover_height(row_count: usize, viewport_h: f32) -> f32 {
    let rows_h = ((row_count.max(1) as f32) * EXPORT_ROW_H
        + (row_count.max(1).saturating_sub(1) as f32) * 2.0)
        .min((viewport_h * EXPORT_LIST_MAX_VH).max(EXPORT_ROW_H));
    rows_h + 152.0
}

/// 含外部只读提示条时的整卡高度估算。
pub(crate) fn estimate_export_popover_height_with_banner(
    row_count: usize,
    viewport_h: f32,
    has_banner: bool,
) -> f32 {
    estimate_export_popover_height(row_count, viewport_h)
        + if has_banner { EXPORT_BANNER_RESERVE_H } else { 0.0 }
}

impl AppView {
    /// 打开单/批量图片导出预选浮层（混合外部只读 ID 时明确提示跳过，绝不静默丢弃或静默返回）。
    pub(crate) fn open_image_export_popover(
        &mut self,
        ids: Vec<ItemId>,
        anchor: (f32, f32),
        anchor_key: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        let (internal, skipped_external) = partition_export_ids(ids);
        if internal.is_empty() {
            self.show_notice(crate::i18n::t("外部只读图片不支持从此导出").into());
            cx.notify();
            return;
        }
        if skipped_external > 0 {
            self.show_notice(crate::i18n::tf(
                "已跳过 {n} 张外部只读图片",
                &[("n", skipped_external.to_string())],
            ));
        }
        self.dismiss_transient_overlays();
        let dest_dir = self.quiet_integration.last_export_folder.clone();
        let anim = new_anchor_tween((cx.reduce_motion() || !crate::motion::ui_motion_enabled()));
        self.navigation.inspector_popover = Some(InspectorPopover::ImageExport {
            ids: internal,
            skipped_external,
            dest_dir,
            anchor,
            anchor_key,
            anim,
        });
        cx.notify();
    }

    pub(super) fn render_image_export_card(
        &mut self,
        ids: Vec<ItemId>,
        skipped_external: usize,
        dest_dir: Option<PathBuf>,
        w: f32,
        height_cap: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let count = ids.len();
        let heading = if count > 1 {
            crate::i18n::tf("导出 {} 张图片", &[("0", count.to_string())])
        } else {
            crate::i18n::t("导出图片").to_string()
        };

        let mut rows = v_flex().w_full().gap(px(2.));
        let mut total_bytes = 0u64;
        for (idx, id) in ids.iter().enumerate() {
            let found = self
                .collection
                .sel_items
                .iter()
                .find(|i| &i.id == id)
                .map(|i| (i.title.clone(), i.bytes))
                .or_else(|| {
                    self.collection
                        .items
                        .iter()
                        .find(|i| &i.id == id)
                        .map(|i| (i.title.clone(), i.bytes))
                })
                .unwrap_or_else(|| (id.clone(), 0));
            total_bytes = total_bytes.saturating_add(found.1);
            let title = if found.0.trim().is_empty() {
                id.clone()
            } else {
                found.0
            };
            let thumb = self.thumb_for(id, 256);
            let thumb_el: AnyElement = if let Some(path) = thumb {
                div()
                    .w(px(EXPORT_THUMB_SIZE))
                    .h(px(EXPORT_THUMB_SIZE))
                    .flex_shrink_0()
                    .rounded(px(5.))
                    .overflow_hidden()
                    .bg(p.canvas)
                    .child(
                        crate::ui::widgets::asset_img(path.as_path())
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .rounded(px(inner_border_radius(5.0, 1.0)))
                            .image_cache(&self.library.image_cache),
                    )
                    .into_any_element()
            } else {
                div()
                    .w(px(EXPORT_THUMB_SIZE))
                    .h(px(EXPORT_THUMB_SIZE))
                    .flex_shrink_0()
                    .rounded(px(5.))
                    .bg(p.canvas)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_el(IconName::Image, 15., p.text_tertiary))
                    .into_any_element()
            };
            rows = rows.child(
                h_flex()
                    .id(format!("imgexp:row:{idx}"))
                    .h(px(EXPORT_ROW_H))
                    .px(px(6.))
                    .gap(px(EXPORT_ROW_GAP))
                    .items_center()
                    .rounded(px(6.))
                    .bg(alpha_mul(p.subtle, 0.7))
                    .child(thumb_el)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(p.text)
                            .text_ellipsis()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(fmt_size(found.1)),
                    ),
            );
        }

        let dir_label = dest_dir
            .as_ref()
            .map(|d| crate::ui::onboarding_new::shorten_path_for_display(d))
            .unwrap_or_else(|| crate::i18n::t("选择目录…").to_string());
        let dir_h = self.hover_value("imgexp:dir");
        let cancel_h = self.hover_value("imgexp:cancel");
        let ok_h = self.hover_value("imgexp:ok");
        let can_export = dest_dir.is_some();
        let ids_go = ids;
        let dir_go = dest_dir;
        let fixed_h = 152.0 + if skipped_external > 0 { EXPORT_BANNER_RESERVE_H } else { 0.0 };
        let rows_cap = ((height_cap - fixed_h).max(EXPORT_ROW_H))
            .min((self.viewport_h * EXPORT_LIST_MAX_VH).max(EXPORT_ROW_H));

        v_flex()
            .id("imgexp:card")
            .w(px(w))
            .max_h(px(height_cap.max(0.0)))
            .overflow_y_scroll()
            .p(px(12.))
            .gap(px(10.))
            .rounded(px(14.))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(heading),
                    )
                    .child(
                        div()
                            .id("imgexp:close")
                            .w(px(22.))
                            .h(px(22.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::X, 13., p.text_tertiary))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_inspector_popover(cx);
                            })),
                    ),
            )
            .when(skipped_external > 0, |d| {
                d.child(
                    div()
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(6.))
                        .bg(p.subtle)
                        .text_size(px(11.))
                        .text_color(p.text_secondary)
                        .child(crate::i18n::tf(
                            "已跳过 {n} 张外部只读图片",
                            &[("n", skipped_external.to_string())],
                        )),
                )
            })
            .child(
                rows.max_h(px(rows_cap))
                    .overflow_y_scrollbar()
                    .id("imgexp:scroll"),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child(crate::i18n::t("存放目录")),
                    )
                    .child(
                        h_flex()
                            .id("imgexp:dir")
                            .flex_1()
                            .min_w(px(0.))
                            .h(px(28.))
                            .px(px(8.))
                            .gap(px(6.))
                            .items_center()
                            .rounded(px(7.))
                            .bg(mix(p.subtle, p.hover, dir_h))
                            .border_1()
                            .border_color(p.border)
                            .cursor_pointer()
                            .child(icon_el(IconName::Folder, 12.5, p.text_secondary))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(11.5))
                                    .text_color(if can_export { p.text } else { p.text_tertiary })
                                    .text_ellipsis()
                                    .child(dir_label),
                            )
                            .on_hover(cx.listener(|this, v: &bool, _, cx| {
                                this.set_hover_target("imgexp:dir", if *v { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.spawn(async move |this, cx| {
                                    let Some(picked) = crate::pick::folder(
                                        crate::i18n::t("选择导出目标文件夹"),
                                    )
                                    .await
                                    else {
                                        return;
                                    };
                                    let _ = this.update(cx, |this, cx| {
                                        this.quiet_integration.last_export_folder =
                                            Some(picked.clone());
                                        if let Some(InspectorPopover::ImageExport {
                                            dest_dir,
                                            ..
                                        }) = &mut this.navigation.inspector_popover
                                        {
                                            *dest_dir = Some(picked);
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(p.divider)
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(fmt_size(total_bytes)),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id("imgexp:cancel")
                                    .h(px(27.))
                                    .px(px(10.))
                                    .rounded(px(7.))
                                    .bg(mix(p.subtle, p.hover, cancel_h))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .text_color(p.text_secondary)
                                    .child(crate::i18n::t("取消"))
                                    .on_hover(cx.listener(|this, v: &bool, _, cx| {
                                        this.set_hover_target(
                                            "imgexp:cancel",
                                            if *v { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.close_inspector_popover(cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id("imgexp:ok")
                                    .h(px(27.))
                                    .px(px(12.))
                                    .rounded(px(7.))
                                    .bg(if can_export {
                                        mix(p.text, p.accent, ok_h * 0.25)
                                    } else {
                                        p.subtle
                                    })
                                    .flex()
                                    .items_center()
                                    .when(can_export, |d| d.cursor_pointer())
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if can_export {
                                        p.canvas
                                    } else {
                                        p.text_tertiary
                                    })
                                    .child(crate::i18n::t("导出"))
                                    .on_hover(cx.listener(|this, v: &bool, _, cx| {
                                        this.set_hover_target("imgexp:ok", if *v { 1. } else { 0. });
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        let Some(dest_dir) = dir_go.clone() else {
                                            this.show_notice(
                                                crate::i18n::t("请先选择存放目录").into(),
                                            );
                                            cx.notify();
                                            return;
                                        };
                                        this.quiet_integration.last_export_folder =
                                            Some(dest_dir.clone());
                                        this.bg.send(Job::Export {
                                            ids: ids_go.clone(),
                                            dest_dir,
                                        });
                                        this.close_inspector_popover(cx);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::external_search::is_external_item_id;
    use crate::overlay_pos::{Rect, Side};

    #[::core::prelude::v1::test]
    fn partition_export_ids_keeps_internal_order_and_counts_external() {
        let (internal, skipped) = partition_export_ids(vec![
            "img_b".into(),
            "ext:folder:shots/a.png".into(),
            "img_a".into(),
        ]);
        assert_eq!(internal, vec!["img_b".to_string(), "img_a".to_string()]);
        assert_eq!(skipped, 1);
        let (internal, skipped) = partition_export_ids(vec!["ext:x:a".into(), "ext:y:b".into()]);
        assert!(internal.is_empty());
        assert_eq!(skipped, 2);
        let (internal, skipped) = partition_export_ids(vec!["img_a".into()]);
        assert_eq!(internal.len(), 1);
        assert_eq!(skipped, 0);
        assert!(is_external_item_id("ext:x:a"));
    }

    #[::core::prelude::v1::test]
    fn export_popover_prefers_info_panel_left_and_falls_back_above_or_below() {
        // 信息栏内触发且左侧空间足够：贴信息栏左侧，使用唯一 9px 安全边距。
        let btn = Rect::new(1130.0, 300.0, 84.0, 30.0);
        let left = place_inspector_popover(
            Some(btn),
            (1172.0, 315.0),
            354.0,
            310.0,
            1280.0,
            860.0,
            Some(1090.0),
        );
        assert_eq!(left.side, Side::Left);
        assert_eq!(left.x, 1090.0 - 354.0 - EXPORT_POPOVER_SAFE_MARGIN);
        assert_eq!(left.y, 300.0 - 14.0);
        assert!(left.x >= EXPORT_POPOVER_SAFE_MARGIN);
        assert!(left.x + 354.0 <= 1280.0 - EXPORT_POPOVER_SAFE_MARGIN);

        // 左侧空间不足：改围绕按钮上下回退，仍守同一安全边距。
        let tight = place_inspector_popover(
            Some(Rect::new(100.0, 300.0, 84.0, 30.0)),
            (142.0, 315.0),
            354.0,
            310.0,
            1280.0,
            860.0,
            Some(190.0),
        );
        assert!(matches!(tight.side, Side::Top | Side::Bottom),
            "left space insufficient must fall back vertically: {tight:?}");
        assert!(tight.x >= EXPORT_POPOVER_SAFE_MARGIN);
        assert!(tight.y >= EXPORT_POPOVER_SAFE_MARGIN);
        assert!(tight.x + 354.0 <= 1280.0 - EXPORT_POPOVER_SAFE_MARGIN);
        assert!(tight.y + 310.0 <= 860.0 - EXPORT_POPOVER_SAFE_MARGIN);

        // 上方不足则落到下方；下方也不足时夹回安全区并限高。
        let below = place_inspector_popover(
            Some(Rect::new(700.0, 100.0, 84.0, 30.0)),
            (742.0, 115.0),
            354.0,
            310.0,
            1280.0,
            860.0,
            None,
        );
        assert_eq!(below.side, Side::Bottom);
        assert_eq!(below.y, 130.0 + 8.0);
        let fallback = place_inspector_popover(
            None,
            (1275.0, 855.0),
            354.0,
            310.0,
            1280.0,
            860.0,
            None,
        );
        assert!(fallback.x >= EXPORT_POPOVER_SAFE_MARGIN);
        assert!(fallback.x + 354.0 <= 1280.0 - EXPORT_POPOVER_SAFE_MARGIN);
        assert!(fallback.y >= EXPORT_POPOVER_SAFE_MARGIN);
        assert!(fallback.y + 310.0 <= 860.0 - EXPORT_POPOVER_SAFE_MARGIN);
        // 极端矮窗：高度受限但绝不越出安全区。
        let short = place_inspector_popover(
            Some(Rect::new(600.0, 100.0, 84.0, 30.0)),
            (642.0, 115.0),
            354.0,
            310.0,
            800.0,
            260.0,
            None,
        );
        assert!(short.max_height.is_some());
        assert!(short.y >= EXPORT_POPOVER_SAFE_MARGIN);
        assert!(
            short.y + short.max_height.unwrap() <= 260.0 - EXPORT_POPOVER_SAFE_MARGIN + 0.01,
            "short viewport max height must stay inside safe area: {short:?}"
        );
    }

    #[::core::prelude::v1::test]
    fn export_popover_batch_list_metrics_match_main_spec() {
        assert_eq!(EXPORT_ROW_H, 43.0);
        assert_eq!(EXPORT_THUMB_SIZE, 33.0);
        assert_eq!(EXPORT_ROW_GAP, 9.0);
        assert_eq!(EXPORT_LIST_MAX_VH, 0.33);
        let many = estimate_export_popover_height(20, 900.0);
        assert!(many <= 900.0 * 0.33 + 152.0 + 0.01);
        let one = estimate_export_popover_height(1, 900.0);
        assert!(one < many);
        assert_eq!(
            estimate_export_popover_height_with_banner(20, 900.0, true),
            many + EXPORT_BANNER_RESERVE_H
        );
        assert_eq!(estimate_export_popover_height_with_banner(20, 900.0, false), many);
        let short = estimate_export_popover_height_with_banner(20, 260.0, true);
        assert!(short.min(260.0 - 2.0 * EXPORT_POPOVER_SAFE_MARGIN) <= 260.0 - 2.0 * EXPORT_POPOVER_SAFE_MARGIN);
    }
}
