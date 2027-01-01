//! 设置 → 云同步：按名称选择云端图库（一层、只读、可重试）。

use crate::palette::mix;
use crate::state::cloud_sync::{cloud_new_library_location, sanitize_cloud_library_name};

use super::cloud_sync::*;
use super::rows::*;
use super::*;

impl AppView {
    fn cloud_pick_library_row(
        &mut self,
        s: &SettingsStyle,
        index: usize,
        title: String,
        desc: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = format!("set:conn:cloud:pick-lib:{index}");
        let hover_id = id.clone();
        let hover = if enabled { self.hover_value(&id) } else { 0.0 };
        let bg = mix(s.group_bg, s.control_bg, hover);
        let card = h_flex()
            .id(id)
            .w_full()
            .min_w(px(0.))
            .items_center()
            .gap(px(12.))
            .p(px(13.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(bg)
            .when(enabled, |d| d.cursor_pointer())
            .when(!enabled, |d| d.opacity(0.55))
            .child(icon_el(IconName::Cloud, 19., s.text2))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child(title),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(s.text2)
                            .child(desc),
                    ),
            )
            .child(icon_el(IconName::ChevronRight, 15., s.text3));
        cloud_keyboard_control(card, self.palette.accent, enabled)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if enabled {
                    this.set_hover_target(&hover_id, if *hovered { 1. } else { 0. });
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if enabled {
                    this.cloud_sync_pick_library(index, cx);
                }
            }))
    }

    pub(super) fn render_cloud_pick_library(
        &mut self,
        s: &SettingsStyle,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let list_pending = self.cloud_sync.library_list_pending;
        let list_error = self.cloud_sync.library_list_error.clone();
        let libraries = self.cloud_sync.libraries.clone();
        let inspect_error = self.cloud_sync.inspect_error.clone();
        let run_pending = self.cloud_sync.run.pending;
        let pending = list_pending || self.cloud_sync.inspect_pending || run_pending;
        let provider = self.cloud_sync.provider;
        let bucket = self.cloud_sync.bucket.clone();
        let (lib_name, _) = self.cloud_local_names();
        let generated_preview =
            cloud_new_library_location(&sanitize_cloud_library_name(&lib_name), 0);
        let generated_preview_text =
            cloud_library_location_text(provider, &bucket, &generated_preview);

        let mut root = cloud_page_stack()
            .child(cloud_stepper(&p, s, 2))
            .child(cloud_heading(s, ct("选择云端图库")))
            .child(self.cloud_local_library_block(s));

        if let Some(error) = inspect_error {
            root = root.child(cloud_danger(s, error));
        }

        if list_pending {
            root = root.child(self.cloud_info_surface(
                s,
                vec![
                    cloud_strong(s, ct("正在读取云端图库列表…")),
                    cloud_note(
                        s,
                        ct("只读查看服务地址或存储桶下一层；不会递归，也不会写入云端。"),
                    ),
                ],
            ));
            let cancel_id = "set:conn:cloud:pick-cancel-list";
            return root.child(
                h_flex().w_full().justify_end().child(
                    self.cloud_hover_button(
                        s,
                        cancel_id,
                        SettingsButtonKind::Secondary,
                        ct("取消"),
                        true,
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.cloud_sync_cancel_list_pending();
                            this.cloud_sync_picker_back(window, cx);
                        },
                    )),
                ),
            );
        }

        if let Some(error) = list_error {
            root = root.child(
                self.cloud_info_surface(
                    s,
                    vec![
                        cloud_strong(s, ct("无法读取云端图库列表")),
                        cloud_danger(s, error),
                        cloud_note(
                            s,
                            ct("看不到列表不代表没有云端图库。请检查账号权限或连接；也可以展开高级手动指定已知位置。"),
                        ),
                    ],
                ),
            );
            let retry_id = "set:conn:cloud:pick-retry";
            let back_id = "set:conn:cloud:pick-back";
            return root.child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        self.cloud_hover_button(
                            s,
                            back_id,
                            SettingsButtonKind::Secondary,
                            ct("返回修改连接"),
                            !pending,
                            cx,
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| {
                                this.cloud_sync_picker_back(window, cx);
                            },
                        )),
                    )
                    .child(
                        self.cloud_hover_button(
                            s,
                            retry_id,
                            SettingsButtonKind::Primary,
                            ct("重试"),
                            !pending,
                            cx,
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.cloud_sync_retry_list(cx);
                            },
                        )),
                    ),
            );
        }

        let Some(list) = libraries else {
            root = root.child(self.cloud_info_surface(
                s,
                vec![
                    cloud_strong(s, ct("尚未读取云端图库列表")),
                    cloud_note(s, ct("请重试只读检查，或返回修改连接。")),
                ],
            ));
            return root;
        };

        if list.libraries.is_empty() && !list.truncated {
            root = root.child(self.cloud_info_surface(
                s,
                vec![
                    cloud_strong(s, ct("还没有云端图库")),
                    cloud_note(
                        s,
                        ct("只读检查了这个位置的一层目录。如果图库在更深的子目录或别的位置，请返回展开高级手动指定云端位置。"),
                    ),
                ],
            ));
        } else {
            if list.truncated {
                root = root.child(self.cloud_info_surface(
                    s,
                    vec![
                        cloud_strong(s, ct("云端图库列表未列全")),
                        cloud_danger(
                            s,
                            ct("只显示了一部分结果，可能还有未列出的云端图库。为避免重复建库，这里不直接新建；可重试，或用高级手动指定云端位置。"),
                        ),
                    ],
                ));
            }
            let mut list_surface = v_flex().w_full().min_w(px(0.)).gap(px(8.));
            for (index, entry) in list.libraries.iter().enumerate() {
                list_surface = list_surface.child(self.cloud_pick_library_row(
                    s,
                    index,
                    entry.name.clone(),
                    cloud_library_location_text(provider, &bucket, &entry.location),
                    !pending,
                    cx,
                ));
            }
            root = root.child(list_surface);
        }

        if !list.truncated {
            let new_id = "set:conn:cloud:pick-new";
            let hover = if !pending {
                self.hover_value(new_id)
            } else {
                0.0
            };
            let bg = mix(s.group_bg, s.control_bg, hover);
            let title = ct("新建云端图库");
            let desc = ctf(
                "用当前本机图库「{}」生成独立位置：{}。先只读检查，确认后才会写入云端。",
                &[
                    ("0", lib_name.clone()),
                    ("1", generated_preview_text.clone()),
                ],
            );
            let card = h_flex()
                .id(new_id)
                .w_full()
                .min_w(px(0.))
                .items_center()
                .gap(px(12.))
                .p(px(13.))
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(bg)
                .when(!pending, |d| d.cursor_pointer())
                .when(pending, |d| d.opacity(0.55))
                .child(icon_el(IconName::Plus, 19., s.text2))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(3.))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.text_strong)
                                .child(title),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w(px(0.))
                                .whitespace_normal()
                                .text_size(px(11.5))
                                .line_height(relative(1.4))
                                .text_color(s.text2)
                                .child(desc),
                        ),
                )
                .child(icon_el(IconName::ChevronRight, 15., s.text3));
            root = root.child(
                cloud_keyboard_control(card, p.accent, !pending)
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if !this.cloud_sync.library_list_pending
                            && !this.cloud_sync.inspect_pending
                            && !this.cloud_sync.run.pending
                        {
                            this.set_hover_target(
                                "set:conn:cloud:pick-new",
                                if *hovered { 1. } else { 0. },
                            );
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cloud_sync_choose_new_library(cx);
                    })),
            );
        }

        let back_id = "set:conn:cloud:pick-back";
        let refresh_id = "set:conn:cloud:pick-retry";
        root.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .justify_end()
                .gap(px(8.))
                .child(
                    self.cloud_hover_button(
                        s,
                        back_id,
                        SettingsButtonKind::Secondary,
                        ct("返回修改连接"),
                        !pending,
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.cloud_sync_picker_back(window, cx);
                        },
                    )),
                )
                .child(
                    self.cloud_hover_button(
                        s,
                        refresh_id,
                        SettingsButtonKind::Ghost,
                        ct("刷新列表"),
                        !pending,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cloud_sync_retry_list(cx);
                    })),
                ),
        )
    }
}
