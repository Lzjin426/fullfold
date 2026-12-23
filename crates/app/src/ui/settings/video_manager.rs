//! 设置 › 磁盘空间 ›「管理视频…」独立居中管理弹窗（方案 A「原生清单」）。
//!
//! 头部统计 + 筛选/排序工具条 + 原生清单卡片（真实封面、勾选框/锁、释放按钮）
//! + 底部批量操作条（全选/ⓘ 浮层/释放已选）与默认聚焦取消的释放确认层。

use super::style::VideoManagerStyle;
use super::video_manager_row::{
    VmCheckboxState, render_manager_row, row_hover_key, vm_checkbox,
};
use super::*;

use crate::palette::{
    RADIUS_BUTTON, RADIUS_CARD, RADIUS_CONTROL, RADIUS_DIALOG, RADIUS_POPOVER, alpha_mul, mix,
    transparent,
};
use crate::state::video_manager::{
    VideoManagerFilter, VideoManagerOutsideDownAction, empty_state_copy, info_popover_copy,
    release_selected_label, selected_stats, selected_summary_label, selection_summary, sort_label,
    video_manager_outside_down_action, visible_entries,
};
use crate::ui::shared::modal_shell;
use crate::ui::widgets::{icon_el, with_hairline_border, with_hairline_border_stateful};
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use web_time::Instant;

impl AppView {
    /// 独立居中管理弹窗（叠在设置弹窗之上；点外关闭、抓焦、锁背景）。
    pub(super) fn render_video_manager_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let vm = VideoManagerStyle::new(&p);
        let report = self.storage_usage.clone().unwrap_or_default();
        let entries = report.offline_videos.clone();
        let filter = self.storage.video_manager.filter;
        let sort = self.storage.video_manager.sort;
        let selected = self.storage.video_manager.selected.clone();
        let confirm = self.storage.video_manager.confirm.clone();
        let manager_error = self.storage.video_manager.error.clone();
        let pending = self.storage.video_manager.release_pending();
        let now = Instant::now();

        // 抓焦：确认层未开时聚焦弹窗壳/主按钮；确认层内默认聚焦取消。
        if let Some(confirm) = &confirm {
            if !self.video_manager_cancel_focus.is_focused(window)
                && !self.video_manager_danger_focus.is_focused(window)
            {
                if confirm.confirm_focused {
                    self.video_manager_danger_focus.focus(window, cx);
                } else {
                    self.video_manager_cancel_focus.focus(window, cx);
                }
            }
        } else if !self.video_manager_focus.is_focused(window)
            && !self.video_manager_primary_focus.is_focused(window)
        {
            self.video_manager_focus.focus(window, cx);
        }

        let compact = self.viewport_w - 24.0 < 560.0;
        let avail_w = (self.viewport_w - 24.0).max(240.0);
        let dialog_w = if compact {
            504.0_f32.min(avail_w)
        } else {
            800.0_f32.min(avail_w)
        };
        let dialog_h = 660.0_f32.min((self.viewport_h - 24.0).max(200.0));
        let pad = 20.0;

        let visible = visible_entries(&entries, filter, sort);
        let thumbs: Vec<Option<std::path::PathBuf>> = visible
            .iter()
            .map(|entry| self.thumb_for(&entry.item_id, 256))
            .collect();
        let visuals: Vec<Option<(f32, f32)>> = visible
            .iter()
            .map(|entry| {
                self.storage
                    .video_manager
                    .removal_visual(&entry.item_id, &entry.video_id, now)
            })
            .collect();
        let hovers: Vec<f32> = visible
            .iter()
            .map(|entry| {
                self.hover_value(&row_hover_key(&entry.item_id, &entry.video_id))
            })
            .collect();
        let removing_keys: std::collections::BTreeSet<(String, String)> = self
            .storage
            .video_manager
            .removing
            .iter()
            .map(|row| row.key.clone())
            .collect();

        let (selected_count, selected_bytes) = selected_stats(&entries, &selected);
        let total_bytes = report.offline_video_bytes();
        let selection = selection_summary(&entries, filter, &selected);

        // ---- 头部：线性视频图标 + 标题（数字/· 用 sub 色）+ 本地占用 + 圆形关闭 ----
        let title_left = h_flex()
            .flex_1()
            .min_w(px(0.))
            .items_center()
            .gap(px(8.))
            .child(icon_el(IconName::Video, 20., vm.primary))
            .child(
                h_flex()
                    .min_w(px(0.))
                    .items_center()
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(vm.primary)
                            .child(crate::i18n::t("离线视频")),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(17.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(vm.sub)
                            .child(format!(" · {}", entries.len())),
                    ),
            );
        let close_hover = self.hover_value("vm:close");
        let close_btn = div()
            .id("vm:close")
            .flex_shrink_0()
            .w(px(28.))
            .h(px(28.))
            .rounded(px(crate::palette::RADIUS_PILL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(alpha_mul(vm.hover, close_hover))
            .child(icon_el(
                IconName::X,
                15.,
                mix(vm.secondary, vm.primary, close_hover),
            ))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.set_hover_target("vm:close", if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.close_video_manager(window, cx);
            }));
        let header = h_flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .px(px(pad))
            .pt(px(18.))
            .pb(px(14.))
            .child(title_left)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_size(px(12.))
                            .text_color(vm.sub)
                            .child(crate::i18n::tf(
                                "本地占用 {bytes}",
                                &[("bytes", crate::video_intake::bytes_label(total_bytes))],
                            )),
                    )
                    .child(close_btn),
            );

        // ---- 工具行：筛选分段 + 排序切换 ----
        let mut seg_group = h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(crate::palette::RADIUS_TROUGH))
            .bg(vm.hover);
        for (ix, (item_filter, label)) in [
            (VideoManagerFilter::All, crate::i18n::t("全部")),
            (VideoManagerFilter::Releasable, crate::i18n::t("可释放缓存")),
            (
                VideoManagerFilter::Protected,
                crate::i18n::t("受保护原片与实况"),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let active = filter == item_filter;
            let primary = vm.primary;
            let seg = div()
                .id(format!("vm:filter:{ix}"))
                .flex_shrink_0()
                .h(px(26.))
                .px(px(if compact { 9. } else { 13. }))
                .rounded(px(RADIUS_CONTROL))
                .flex()
                .items_center()
                .justify_center()
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(if active { vm.card } else { transparent() })
                .when(active, |d| d.shadow(vm.segment_shadow.clone()))
                .text_size(px(if compact { 11.5 } else { 12. }))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active { vm.primary } else { vm.secondary })
                .when(!active, |d| d.hover(move |h| h.text_color(primary)))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.set_video_manager_filter(item_filter, cx);
                }));
            seg_group = seg_group.child(seg);
        }

        let sort_hover = self.hover_value("vm:sort");
        let sort_text = sort_label(sort);
        let sort_btn = div()
            .id("vm:sort")
            .flex_shrink_0()
            .h(px(26.))
            .px(px(4.))
            .rounded(px(RADIUS_CONTROL))
            .flex()
            .items_center()
            .gap(px(if compact { 4. } else { 5. }))
            .cursor_pointer()
            .bg(alpha_mul(vm.hover, sort_hover))
            .text_color(mix(vm.secondary, vm.primary, sort_hover))
            .child(icon_el(
                IconName::ArrowDownWideNarrow,
                15.,
                mix(vm.secondary, vm.primary, sort_hover),
            ))
            .child(
                div()
                    .whitespace_nowrap()
                    .text_size(px(if compact { 12. } else { 12.5 }))
                    .font_weight(FontWeight::MEDIUM)
                    .child(sort_text),
            )
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.set_hover_target("vm:sort", if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.toggle_video_manager_sort(cx);
            }));
        let tools = h_flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .px(px(pad))
            .pb(px(14.))
            .child(seg_group)
            .child(sort_btn);

        // ---- 列表：卡片 + 行/分割线或安静空态 ----
        let (empty_message, empty_show_all) = {
            let copy = empty_state_copy(filter);
            (copy.message, copy.show_view_all)
        };
        let mut list = v_flex()
            .id("vm:list")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar();
        if visible.is_empty() {
            let mut empty = v_flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(vm.sub)
                        .child(empty_message),
                );
            if empty_show_all {
                let view_all = with_hairline_border_stateful(
                    div()
                        .id("vm:view-all")
                        .h(px(28.))
                        .px(px(12.))
                        .rounded(px(RADIUS_CONTROL))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(vm.card)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(vm.primary)
                        .child(crate::i18n::t("查看全部")),
                    vm.divider,
                )
                .cursor_pointer()
                .hover(|h| h.opacity(0.85))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.set_video_manager_filter(VideoManagerFilter::All, cx);
                }));
                empty = empty.child(view_all);
            }
            list = list.child(empty);
        } else {
            for (ix, entry) in visible.iter().enumerate() {
                if ix > 0 {
                    list = list.child(
                        div().w_full().pl(px(44.)).pr(px(16.)).child(
                            div().w_full().h(px(1.)).flex_shrink_0().bg(vm.divider),
                        ),
                    );
                }
                let key = (entry.item_id.clone(), entry.video_id.clone());
                list = list.child(render_manager_row(
                    &vm,
                    entry,
                    thumbs[ix].as_deref(),
                    selected.contains(&key),
                    hovers[ix],
                    visuals[ix].unwrap_or((1.0, 0.0)),
                    removing_keys.contains(&key),
                    pending,
                    ix == 0,
                    ix + 1 == visible.len(),
                    compact,
                    cx,
                ));
            }
        }
        let card = with_hairline_border(
            v_flex()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .rounded(px(RADIUS_CARD))
                .bg(vm.card)
                .child(list),
            vm.divider,
        );
        let list_area = v_flex()
            .flex_1()
            .min_h(px(0.))
            .px(px(pad))
            .child(card);

        // ---- 底部操作条：全选 + ⓘ 浮层 + 已选统计 + 释放已选 ----
        let select_state = if selection.partial {
            VmCheckboxState::Partial
        } else if selection.all_selected {
            VmCheckboxState::Checked
        } else {
            VmCheckboxState::Unchecked
        };
        let select_enabled = selection.selectable > 0 && !pending;
        let info_hover = self.hover_value("vm:info");
        let info_open = self.storage.video_manager.info_open
            || self.storage.video_manager.info_hovered;
        let info_btn = div()
            .id("vm:info")
            .flex_shrink_0()
            .w(px(16.))
            .h(px(16.))
            .rounded(px(crate::palette::RADIUS_PILL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .focusable()
            .tab_index(0)
            .when(info_open, |d| d.bg(alpha_mul(vm.hover, 1.2)))
            .child(icon_el(
                IconName::Info,
                14.,
                mix(vm.sub, vm.primary, info_hover),
            ))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.set_hover_target("vm:info", if *hovered { 1. } else { 0. });
                this.storage.video_manager.info_hovered = *hovered;
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.storage.video_manager.info_open = !this.storage.video_manager.info_open;
                cx.notify();
            }));
        let mut info_wrap = div().relative().flex_shrink_0().child(info_btn);
        if info_open {
            let info_w = 310.0_f32.min((dialog_w - 2.0 * pad - 150.0).max(220.0));
            let popover = with_hairline_border_stateful(
                v_flex()
                    .id("vm:info-popover")
                    .absolute()
                    .bottom(px(30.))
                    .left(px(-12.))
                    .w(px(info_w))
                    .p(px(14.))
                    .rounded(px(RADIUS_POPOVER))
                    .bg(vm.card)
                    .shadow(vm.popover_shadow.clone())
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation()),
                vm.divider,
            )
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(relative(1.7))
                    .text_color(vm.secondary)
                    .child(info_popover_copy()),
            );
            info_wrap = info_wrap.child(deferred(popover).with_priority(2));
        }

        let footer_gap = if compact { 5.0 } else { 8.0 };
        let select_label_size = if compact { 12. } else { 13. };
        let select_label = h_flex()
            .items_center()
            .gap(px(footer_gap))
            .when(!select_enabled, |d| d.opacity(0.45))
            .child(vm_checkbox(&vm, select_state))
            .child(
                div()
                    .whitespace_nowrap()
                    .text_size(px(select_label_size))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(vm.primary)
                    .child(crate::i18n::t("全选可释放项")),
            );
        let mut select_all = h_flex()
            .id("vm:pick-all")
            .flex_shrink_0()
            .items_center()
            .gap(px(footer_gap))
            .when(select_enabled, |d| d.cursor_pointer())
            .child(select_label)
            .child(info_wrap);
        if select_enabled {
            select_all = select_all.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.toggle_video_manager_select_all(cx);
            }));
        }

        let primary_key = "vm:release-selected";
        let primary_hover = self.hover_value(primary_key);
        let primary_enabled = selected_count > 0 && !pending;
        let primary_focused = self.video_manager_primary_focus.is_focused(window);
        let primary_bg = if primary_enabled {
            mix(vm.ink, vm.ink_hover, primary_hover)
        } else {
            vm.hover
        };
        let primary_fg = if primary_enabled { vm.ink_fg } else { vm.sub };
        let mut primary_btn = div()
            .id(primary_key)
            .flex_shrink_0()
            .h(px(32.))
            .px(px(if compact { 10. } else { 13. }))
            .rounded(px(RADIUS_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .track_focus(&self.video_manager_primary_focus)
            .bg(primary_bg)
            .text_size(px(if compact { 12. } else { 12.5 }))
            .font_weight(FontWeight::MEDIUM)
            .text_color(primary_fg)
            .whitespace_nowrap()
            .child(release_selected_label());
        if primary_focused && primary_enabled {
            primary_btn = primary_btn.shadow(crate::ui::shared::pill::focus_ring(vm.accent));
        }
        if primary_enabled {
            primary_btn = primary_btn
                .cursor_pointer()
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target(primary_key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_video_release_confirm_batch(window, cx);
                }));
        }

        let footer_row = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .px(px(pad))
            .pt(px(16.))
            .pb(px(16.))
            .child(select_all)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(if compact { 8. } else { 12. }))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_size(px(if compact { 11. } else { 12. }))
                            .text_color(vm.sub)
                            .child(selected_summary_label(selected_count, selected_bytes)),
                    )
                    .child(primary_btn),
            );

        let mut footer = v_flex().flex_shrink_0().w_full();
        if let Some(error) = manager_error.filter(|error| confirm.is_none() && !error.is_empty()) {
            footer = footer.child(
                div()
                    .px(px(pad))
                    .pt(px(10.))
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(vm.danger)
                    .child(error),
            );
        }
        footer = footer.child(footer_row);

        let card = v_flex()
            .relative()
            .w(px(dialog_w))
            .h(px(dialog_h))
            .rounded(px(RADIUS_DIALOG))
            .bg(vm.shell)
            .shadow(vm.dialog_shadow.clone())
            .track_focus(&self.video_manager_focus)
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if this.storage.video_manager.info_open
                        || this.storage.video_manager.info_hovered
                    {
                        this.storage.video_manager.info_open = false;
                        this.storage.video_manager.info_hovered = false;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(header)
            .child(tools)
            .child(list_area)
            .child(footer);

        let mut root = modal_shell::frame()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    match video_manager_outside_down_action(
                        this.storage.video_manager.release_pending(),
                        this.storage.video_manager.confirm.is_some(),
                    ) {
                        VideoManagerOutsideDownAction::Ignore => {}
                        VideoManagerOutsideDownAction::CancelConfirm => {
                            this.cancel_video_release_confirm(window, cx);
                        }
                        VideoManagerOutsideDownAction::CloseManager => {
                            this.close_video_manager(window, cx);
                        }
                    }
                }),
            )
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(modal_shell::backdrop(hsla(
                0.,
                0.,
                0.,
                modal_shell::scrim_alpha(vm.is_dark),
            )))
            .child(modal_shell::centered().child(card));

        if let Some(confirm) = confirm {
            let confirm_overlay =
                self.render_video_release_confirm(&vm, &p, &confirm, cx);
            root = root.child(confirm_overlay);
        }
        root
    }
}
