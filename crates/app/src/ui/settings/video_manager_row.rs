//! 离线视频管理弹窗的清单行、勾选框与封面（方案 A「原生清单」）。

use super::style::VideoManagerStyle;
use super::*;

use crate::api::OfflineVideoEntry;
use crate::palette::{
    RADIUS_BUTTON, RADIUS_CARD, RADIUS_CHIP, alpha_mul, inner_border_radius, transparent,
};
use crate::state::video_manager::{date_label, source_label};
use crate::ui::widgets::{
    asset_img, icon_el, with_hairline_border, with_hairline_border_stateful,
};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;

pub(super) const VM_ROW_H: f32 = 70.0;
pub(super) const VM_SLOT_W: f32 = 16.0;
pub(super) const VM_THUMB_W: f32 = 88.0;
pub(super) const VM_THUMB_H: f32 = 50.0;
pub(super) const VM_ACTION_W: f32 = 86.0;

pub(super) fn row_hover_key(item_id: &str, video_id: &str) -> String {
    format!("vm:row:{item_id}:{video_id}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VmCheckboxState {
    Unchecked,
    Checked,
    Partial,
}

/// 16×16 圆角 4 清单勾选框：未选＝card 底 + 主色 23% 描边；选中/半选＝ink 底 + card 色勾/减。
pub(super) fn vm_checkbox(vm: &VideoManagerStyle, state: VmCheckboxState) -> Div {
    let filled = !matches!(state, VmCheckboxState::Unchecked);
    let surface = div()
        .w(px(16.))
        .h(px(16.))
        .flex_shrink_0()
        .rounded(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .bg(if filled { vm.ink } else { vm.card });
    let surface = with_hairline_border(
        surface,
        if filled { vm.ink } else { vm.accent_border },
    );
    match state {
        VmCheckboxState::Unchecked => surface,
        VmCheckboxState::Checked => surface.child(icon_el(IconName::Check, 11., vm.ink_fg)),
        VmCheckboxState::Partial => surface.child(icon_el(IconName::Minus, 10., vm.ink_fg)),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_manager_row(
    vm: &VideoManagerStyle,
    entry: &OfflineVideoEntry,
    thumb: Option<&std::path::Path>,
    selected: bool,
    hover: f32,
    visual: (f32, f32),
    is_removing: bool,
    pending: bool,
    first: bool,
    last: bool,
    compact: bool,
    cx: &mut Context<AppView>,
) -> Stateful<Div> {
    let releasable = entry.protection.is_none();
    let item_id = entry.item_id.clone();
    let video_id = entry.video_id.clone();
    let hover_key = row_hover_key(&item_id, &video_id);
    let hover_key_cb = hover_key.clone();
    let pick_id = item_id.clone();
    let pick_vid = video_id.clone();
    let release_id = item_id.clone();
    let release_vid = video_id.clone();

    // 16px 固定槽：可释放行放勾选框，受保护行改线性小锁（不可点选/不可释放）。
    let interactive = releasable && !is_removing && !pending;
    let slot: AnyElement = if releasable {
        let state = if selected {
            VmCheckboxState::Checked
        } else {
            VmCheckboxState::Unchecked
        };
        let hit = div()
            .id(format!("vm:pick:{item_id}:{video_id}"))
            .w(px(VM_SLOT_W))
            .h(px(VM_SLOT_W))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .when(interactive, |d| d.cursor_pointer().hover(|h| h.opacity(0.82)))
            .when(!interactive, |d| d.opacity(0.45))
            .child(vm_checkbox(vm, state));
        let hit = if interactive {
            hit.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.toggle_video_manager_selection(pick_id.clone(), pick_vid.clone(), cx);
            }))
        } else {
            hit
        };
        hit.into_any_element()
    } else {
        div()
            .w(px(VM_SLOT_W))
            .h(px(VM_SLOT_W))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(icon_el(IconName::Lock, 14., vm.sub))
            .into_any_element()
    };

    // 真实封面缩略图（16:9，圆角 6）；加载前只显示轻底占位，不用纯色块冒充封面。
    let thumb_inner = inner_border_radius(RADIUS_CHIP, 1.0);
    let mut thumb_box = div()
        .relative()
        .flex_shrink_0()
        .w(px(VM_THUMB_W))
        .h(px(VM_THUMB_H))
        .rounded(px(RADIUS_CHIP))
        .bg(vm.thumb_bg);
    thumb_box = with_hairline_border(thumb_box, alpha_mul(vm.divider, 0.8));
    if let Some(path) = thumb {
        thumb_box = thumb_box.child(
            asset_img(path)
                .size_full()
                .rounded(px(thumb_inner))
                .object_fit(ObjectFit::Cover),
        );
    } else {
        thumb_box = thumb_box.child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(icon_el(IconName::Video, 18., vm.sub)),
        );
    }
    if entry.duration_ms > 0 {
        thumb_box = thumb_box.child(
            div()
                .absolute()
                .right(px(4.))
                .bottom(px(4.))
                .px(px(4.))
                .py(px(1.))
                .rounded(px(4.))
                .bg(vm.badge_bg)
                .text_size(px(10.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(vm.badge_fg)
                .whitespace_nowrap()
                .child(crate::ui::video::labels::clock_ms(entry.duration_ms)),
        );
    }

    let date = date_label(entry.added_at_ms);
    let meta = if date.is_empty() {
        source_label(entry)
    } else {
        format!("{} · {}", source_label(entry), date)
    };
    let title = if entry.title.trim().is_empty() {
        crate::i18n::t("未命名视频").to_string()
    } else {
        entry.title.clone()
    };
    let text_col = v_flex()
        .flex_1()
        .min_w(px(0.))
        .gap(px(5.))
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(vm.primary)
                .child(title),
        )
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.))
                .text_color(vm.sub)
                .child(meta),
        );

    let size = h_flex()
        .flex_shrink_0()
        .w(px(if compact { 62. } else { 76. }))
        .justify_end()
        .child(
            div()
                .whitespace_nowrap()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(vm.primary)
                .child(crate::video_intake::bytes_label(entry.bytes)),
        );

    let action: AnyElement = if releasable {
        let enabled = !is_removing && !pending;
        let base = div()
            .id(format!("vm:release:{item_id}:{video_id}"))
            .h(px(28.))
            .px(px(12.))
            .rounded(px(RADIUS_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .bg(vm.hover)
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(vm.primary)
            .whitespace_nowrap()
            .child(crate::i18n::t("释放缓存"));
        let base = with_hairline_border_stateful(base, transparent());
        let hover_bg = alpha_mul(vm.hover, 1.9);
        let hover_border = vm.divider;
        let button = if enabled {
            let btn = base
                .cursor_pointer()
                .hover(move |h| h.bg(hover_bg).border_color(hover_border))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_video_release_confirm_single(
                        release_id.clone(),
                        release_vid.clone(),
                        window,
                        cx,
                    );
                }));
            btn
        } else {
            base.opacity(0.5)
        };
        h_flex()
            .flex_shrink_0()
            .w(px(VM_ACTION_W))
            .items_center()
            .justify_center()
            .child(button)
            .into_any_element()
    } else {
        h_flex()
            .flex_shrink_0()
            .w(px(VM_ACTION_W))
            .items_center()
            .justify_center()
            .child(
                div()
                    .whitespace_nowrap()
                    .text_size(px(12.))
                    .text_color(vm.sub)
                    .child(crate::i18n::t("受保护")),
            )
            .into_any_element()
    };

    let inner_r = inner_border_radius(RADIUS_CARD, 1.0);
    let row_bg = if selected {
        vm.selected_bg
    } else {
        alpha_mul(vm.hover, hover.clamp(0., 1.))
    };
    h_flex()
        .id(format!("vm:row:{item_id}:{video_id}"))
        .relative()
        .w_full()
        .h(px(VM_ROW_H))
        .flex_shrink_0()
        .items_center()
        .gap(px(12.))
        .px(px(16.))
        .when(first, |d| {
            d.rounded_tl(px(inner_r)).rounded_tr(px(inner_r))
        })
        .when(last, |d| {
            d.rounded_bl(px(inner_r)).rounded_br(px(inner_r))
        })
        .bg(row_bg)
        .opacity(visual.0)
        .left(px(visual.1))
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            this.set_hover_target(&hover_key_cb, if *hovered { 1. } else { 0. });
            cx.notify();
        }))
        .child(slot)
        .child(thumb_box)
        .child(text_col)
        .child(size)
        .child(action)
}
