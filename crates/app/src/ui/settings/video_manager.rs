//! 设置 › 磁盘空间 ›「管理视频…」独立居中管理弹窗（方案 A）。
//!
//! 顶部统计 + 筛选/排序工具条、视频行（缩略图/时长/标题/来源/大小/保护锁标/释放按钮）、
//! 底部悬浮批量操作条，以及默认聚焦取消的释放确认层。

use super::rows::*;
use super::*;

use crate::api::OfflineVideoEntry;
use crate::palette::{RADIUS_CONTROL, RADIUS_DIALOG, RADIUS_PILL, inner_border_radius};
use crate::state::video_manager::{
    VideoManagerFilter, VideoManagerSort, batch_release_label, date_label,
    selectable_keys, selected_stats, selected_summary_label, source_label, visible_entries,
};
use crate::ui::shared::modal_shell;
use crate::ui::widgets::{asset_img, checkbox_visual, icon_el};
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
        let s = SettingsStyle::dialog(p.is_dark);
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

        let dialog_w = 800.0_f32.min((self.viewport_w - 32.0).max(320.0));
        let dialog_h = (self.viewport_h * 0.86)
            .clamp(280.0, 660.0)
            .min((self.viewport_h - 24.0).max(240.0));
        let compact = dialog_w < 560.0;
        let pad = if compact { 12.0 } else { 20.0 };
        let thumb_w = if compact { 68.0 } else { 88.0 };
        let thumb_h = if compact { 40.0 } else { 50.0 };
        let lock_w = if compact { 108.0 } else { 128.0 };
        let release_w = if compact { 72.0 } else { 84.0 };
        let size_w = if compact { 58.0 } else { 72.0 };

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
        let removing_keys: std::collections::BTreeSet<(String, String)> = self
            .storage
            .video_manager
            .removing
            .iter()
            .map(|row| row.key.clone())
            .collect();

        let (selected_count, selected_bytes) = selected_stats(&entries, &selected);
        let total_bytes = report.offline_video_bytes();
        let visible_selectable = selectable_keys(&entries, filter);
        let visible_selected = visible_selectable
            .iter()
            .filter(|key| selected.contains(*key))
            .count();
        let all_visible_selected =
            !visible_selectable.is_empty() && visible_selected == visible_selectable.len();
        let partial_visible = visible_selected > 0 && !all_visible_selected;

        // ---- 顶部工具条 ----
        let title = crate::i18n::tf(
            "离线视频 · {count}",
            &[("count", entries.len().to_string())],
        );
        let subtitle = format!(
            "{}　{}",
            selected_summary_label(selected_count, selected_bytes),
            crate::i18n::tf(
                "本地占用 {bytes}",
                &[("bytes", crate::video_intake::bytes_label(total_bytes))],
            ),
        );
        let header = h_flex()
            .flex_shrink_0()
            .items_start()
            .justify_between()
            .gap(px(10.))
            .px(px(pad))
            .pt(px(16.))
            .pb(px(10.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(if compact { 16. } else { 17. }))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child(title),
                    )
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(if compact { 11. } else { 12. }))
                            .text_color(s.text2)
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .id("vm:close")
                    .flex_shrink_0()
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(RADIUS_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|d| d.bg(s.hover))
                    .child(icon_el(IconName::X, 14., s.text2))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.close_video_manager(window, cx);
                    })),
            );

        // 筛选胶囊 + 排序切换
        let mut filter_group = h_flex().flex_1().min_w(px(0.)).items_center().gap(px(4.));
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
            let pill = div()
                .id(format!("vm:filter:{ix}"))
                .flex_shrink_0()
                .h(px(26.))
                .px(px(if compact { 8. } else { 10. }))
                .rounded(px(RADIUS_PILL))
                .flex()
                .items_center()
                .justify_center()
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(if active {
                    p.accent_soft
                } else {
                    crate::palette::transparent()
                })
                .text_size(px(if compact { 11. } else { 11.5 }))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active { p.accent } else { s.text2 })
                .when(!active, |d| d.hover(|h| h.bg(s.hover)))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.set_video_manager_filter(item_filter, cx);
                }));
            filter_group = filter_group.child(pill);
        }
        let sort_key = "vm:sort";
        let sort_hover = self.hover_value(sort_key);
        let sort_label = match sort {
            VideoManagerSort::SizeDesc => crate::i18n::t("体积最大"),
            VideoManagerSort::TimeDesc => crate::i18n::t("时间最新"),
        };
        let sort_btn = button_shell(
            &s,
            sort_key,
            SettingsButtonKind::Secondary,
            sort_hover,
            true,
        )
        .flex_shrink_0()
        .gap(px(5.))
        .px(px(if compact { 8. } else { 10. }))
        .child(icon_el(IconName::ArrowUpDown, 11., s.text3))
        .child(
            div()
                .whitespace_nowrap()
                .text_size(px(if compact { 11. } else { 11.5 }))
                .child(sort_label),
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
            .pb(px(10.))
            .child(filter_group)
            .child(sort_btn);

        // ---- 视频列表 ----
        let mut list = v_flex()
            .id("vm:list")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .py(px(2.));
        if visible.is_empty() {
            let empty_text = match filter {
                VideoManagerFilter::All => crate::i18n::t("暂无本地离线视频"),
                VideoManagerFilter::Releasable => crate::i18n::t("可释放缓存已清空"),
                VideoManagerFilter::Protected => crate::i18n::t("暂无受保护视频"),
            };
            list = list.child(
                v_flex()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .py(px(if compact { 36. } else { 56. }))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(s.text2)
                            .child(empty_text),
                    ),
            );
        } else {
            for (ix, entry) in visible.iter().enumerate() {
                if ix > 0 {
                    list = list.child(div().w_full().h(px(1.)).flex_shrink_0().bg(s.divider));
                }
                let key = (entry.item_id.clone(), entry.video_id.clone());
                let is_selected = selected.contains(&key);
                let is_removing = removing_keys.contains(&key);
                list = list.child(render_manager_row(
                    &s,
                    &p,
                    entry,
                    thumbs[ix].as_deref(),
                    is_selected,
                    compact,
                    visual(visuals[ix]),
                    is_removing,
                    pad,
                    thumb_w,
                    thumb_h,
                    lock_w,
                    release_w,
                    size_w,
                    cx,
                ));
            }
        }

        // ---- 底部悬浮批量操作条 ----
        let checkbox_box = if partial_visible {
            checkbox_visual(false, &p).child(icon_el(IconName::Minus, 10., p.accent))
        } else {
            checkbox_visual(all_visible_selected, &p)
        };
        let mut select_all = h_flex()
            .id("vm:pick-all")
            .flex_shrink_0()
            .items_center()
            .gap(px(6.))
            .child(checkbox_box);
        let selectable_empty = visible_selectable.is_empty();
        let select_csv = if selectable_empty { 0.45 } else { 1.0 };
        select_all = select_all
            .opacity(select_csv)
            .when(!selectable_empty && !pending, |d| {
                d.cursor_pointer().hover(|h| h.opacity(0.8))
            })
            .child(
                div()
                    .whitespace_nowrap()
                    .text_size(px(if compact { 11. } else { 11.5 }))
                    .text_color(s.text2)
                    .child(crate::i18n::t("全选可释放项")),
            );
        if !selectable_empty && !pending {
            select_all = select_all.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.toggle_video_manager_select_all(cx);
            }));
        }

        let primary_key = "vm:release-selected";
        let primary_hover = self.hover_value(primary_key);
        let primary_enabled = selected_count > 0 && !pending;
        let batch_label = batch_release_label(selected_count, selected_bytes);
        let primary_focused = self.video_manager_primary_focus.is_focused(window);
        let mut primary_btn = button_shell(
            &s,
            primary_key,
            SettingsButtonKind::Primary,
            if primary_enabled { primary_hover } else { 0.0 },
            primary_enabled,
        )
        .track_focus(&self.video_manager_primary_focus)
        .when(primary_focused && primary_enabled, |b| {
            b.shadow(crate::ui::shared::pill::focus_ring(p.accent))
        })
        .child(
            div()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(batch_label.clone()),
        );
        if primary_enabled {
            primary_btn = primary_btn
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target("vm:release-selected", if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_video_release_confirm_batch(window, cx);
                }));
        }
        if compact {
            primary_btn = primary_btn.flex_1().min_w(px(0.));
        }
        let footer_row = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .px(px(pad))
            .pt(px(10.))
            .pb(px(8.))
            .child(select_all)
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .justify_end()
                    .child(primary_btn),
            );
        let note = div().px(px(pad)).pb(px(12.)).child(
            div()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(if compact { 10.5 } else { 11. }))
                .line_height(relative(1.4))
                .text_color(s.text2)
                .child(crate::i18n::t(
                    "仅删除本地离线视频文件，保留封面、网页剪藏正文与原链接，随时可重新下载",
                )),
        );
        let mut bottom = v_flex()
            .flex_shrink_0()
            .w_full()
            .child(div().w_full().h(px(1.)).flex_shrink_0().bg(s.divider))
            .child(footer_row);
        if let Some(error) = manager_error.filter(|error| confirm.is_none() && !error.is_empty()) {
            bottom = bottom.child(
                div()
                    .px(px(pad))
                    .pb(px(6.))
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(p.danger)
                    .child(error),
            );
        }
        bottom = bottom.child(note);

        let card = v_flex()
            .relative()
            .w(px(dialog_w))
            .h(px(dialog_h))
            .rounded(px(RADIUS_DIALOG))
            .bg(s.modal_bg)
            .shadow(s.dialog_shadow.clone())
            .track_focus(&self.video_manager_focus)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(header)
            .child(tools)
            .child(list)
            .child(bottom);

        let mut root = modal_shell::frame()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    use crate::state::video_manager::{
                        VideoManagerOutsideDownAction, video_manager_outside_down_action,
                    };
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
                modal_shell::scrim_alpha(s.is_dark),
            )))
            .child(modal_shell::centered().child(card));

        if let Some(confirm) = confirm {
            root = root.child(self.render_video_release_confirm(&s, &p, &confirm, compact, cx));
        }
        root
    }
}

fn visual(value: Option<(f32, f32)>) -> (f32, f32) {
    value.unwrap_or((1.0, 0.0))
}

#[allow(clippy::too_many_arguments)]
fn render_manager_row(
    s: &SettingsStyle,
    p: &crate::palette::Palette,
    entry: &OfflineVideoEntry,
    thumb: Option<&std::path::Path>,
    selected: bool,
    compact: bool,
    visual: (f32, f32),
    is_removing: bool,
    pad: f32,
    thumb_w: f32,
    thumb_h: f32,
    lock_w: f32,
    release_w: f32,
    size_w: f32,
    cx: &mut Context<AppView>,
) -> Div {
    let releasable = entry.protection.is_none();
    let item_id = entry.item_id.clone();
    let video_id = entry.video_id.clone();
    let pick_id = item_id.clone();
    let pick_vid = video_id.clone();
    let release_id = item_id.clone();
    let release_vid = video_id.clone();

    let checkbox = div()
        .id(format!("vm:pick:{item_id}:{video_id}"))
        .flex_shrink_0()
        .w(px(18.))
        .h(px(18.))
        .flex()
        .items_center()
        .justify_center();
    let checkbox = if releasable && !is_removing {
        checkbox
            .cursor_pointer()
            .hover(|d| d.opacity(0.8))
            .child(checkbox_visual(selected, p))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.toggle_video_manager_selection(pick_id.clone(), pick_vid.clone(), cx);
            }))
    } else {
        checkbox.opacity(0.38).child(checkbox_visual(false, p))
    };

    let mut thumb_box = div()
        .relative()
        .flex_shrink_0()
        .w(px(thumb_w))
        .h(px(thumb_h))
        .rounded(px(inner_border_radius(RADIUS_CONTROL, 1.0)))
        .bg(p.subtle);
    if let Some(path) = thumb {
        thumb_box = thumb_box.child(
            asset_img(path)
                .size_full()
                .rounded(px(inner_border_radius(RADIUS_CONTROL, 1.0)))
                .object_fit(ObjectFit::Cover),
        );
    } else {
        thumb_box = thumb_box.child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(icon_el(IconName::Video, 20., p.text_tertiary)),
        );
    }
    if entry.duration_ms > 0 {
        thumb_box = thumb_box.child(
            div()
                .absolute()
                .right(px(4.))
                .bottom(px(4.))
                .px(px(5.))
                .py(px(1.5))
                .rounded(px(RADIUS_PILL))
                .bg(hsla(0., 0., 0., 0.62))
                .text_size(px(9.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(0., 0., 1., 0.96))
                .whitespace_nowrap()
                .child(crate::ui::video::labels::clock_ms(entry.duration_ms)),
        );
    }

    let meta = {
        let date = date_label(entry.added_at_ms);
        if date.is_empty() {
            source_label(entry)
        } else {
            format!("{} · {}", source_label(entry), date)
        }
    };
    let title = if entry.title.trim().is_empty() {
        crate::i18n::t("未命名视频").to_string()
    } else {
        entry.title.clone()
    };
    let title_div = div()
        .w_full()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(if compact { 12.5 } else { 13. }))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text)
        .child(title);
    let meta_div = div()
        .w_full()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(if compact { 10.5 } else { 11.5 }))
        .text_color(p.text_tertiary)
        .child(meta);

    let size_div = div()
        .flex_shrink_0()
        .w(px(size_w))
        .text_right()
        .whitespace_nowrap()
        .text_size(px(if compact { 11. } else { 12. }))
        .font_weight(FontWeight::MEDIUM)
        .text_color(s.text2)
        .child(crate::video_intake::bytes_label(entry.bytes));

    let action = if entry.protection.is_some() {
        h_flex()
            .flex_shrink_0()
            .w(px(lock_w))
            .items_center()
            .justify_end()
            .gap(px(4.))
            .text_color(s.text3)
            .child(icon_el(IconName::Lock, 11., s.text3))
            .child(
                div()
                    .whitespace_nowrap()
                    .text_size(px(if compact { 10. } else { 11. }))
                    .child(crate::i18n::t("受保护 · 不可释放")),
            )
            .into_any_element()
    } else {
        let button = button_shell(
            s,
            &format!("vm:release:{item_id}:{video_id}"),
            SettingsButtonKind::Secondary,
            0.0,
            !is_removing,
        )
        .w(px(release_w))
        .px(px(0.))
        .hover(|d| d.opacity(0.86))
        .child(
            div()
                .whitespace_nowrap()
                .text_size(px(if compact { 11. } else { 11.5 }))
                .child(crate::i18n::t("释放缓存")),
        );
        let button = if is_removing {
            button
        } else {
            button.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.open_video_release_confirm_single(
                    release_id.clone(),
                    release_vid.clone(),
                    window,
                    cx,
                );
            }))
        };
        h_flex()
            .flex_shrink_0()
            .w(px(lock_w))
            .justify_end()
            .child(button)
            .into_any_element()
    };

    let row = h_flex()
        .w_full()
        .relative()
        .items_center()
        .gap(px(if compact { 8. } else { 10. }))
        .px(px(pad))
        .py(px(if compact { 8. } else { 10. }))
        .opacity(visual.0)
        .left(px(visual.1))
        .child(checkbox)
        .child(thumb_box)
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .child(title_div)
                .child(meta_div),
        )
        .child(size_div)
        .child(action);
    row
}
