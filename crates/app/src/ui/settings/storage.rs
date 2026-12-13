//! 「设置 → 存储与数据」：当前储存库、缓存占用与本地文件安心承诺。

use super::*;
use crate::bg::Job;
use crate::video_intake;

impl AppView {
    /// 请求刷新缓存占用（进入存储页 / 清理完成后调用；重复请求合并）。
    pub(crate) fn request_cache_usage(&mut self, cx: &mut Context<Self>) {
        if self.cache_pending {
            return;
        }
        self.cache_pending = true;
        self.bg.send(Job::CacheUsage);
        cx.notify();
    }

    /// 一键清理缩略图缓存：只删可重建的派生文件，绝不碰剪藏与图片原件。
    pub(crate) fn clear_thumb_cache(&mut self, cx: &mut Context<Self>) {
        if self.cache_pending {
            return;
        }
        self.cache_pending = true;
        self.bg.send(Job::ClearCache);
        cx.notify();
    }

    pub(super) fn render_settings_storage(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let lib_name = self
            .lib
            .as_ref()
            .map(|l| l.name.clone())
            .unwrap_or_else(|| "未打开储存库".to_string());
        let lib_root = self.lib.as_ref().map(|l| l.root.clone());
        let lib_root_display = lib_root
            .as_ref()
            .map(|r| r.display().to_string())
            .unwrap_or_else(|| "请选择或新建一个本地储存库".to_string());
        let open_lib_hover = self.hover_value("set:store:open-lib");
        let switch_hover = self.hover_value("set:store:switch");
        let rescan_hover = self.hover_value("set:store:rescan");
        let clear_hover = self.hover_value("set:store:clear");
        let logs_hover = self.hover_value("set:store:logs");
        let lib_root_click = lib_root.clone();

        let small_btn = |id: &str, label: &str, hover: f32| {
            text_button(&p, id, TextButtonKind::Secondary, hover)
                .h(px(28.))
                .px(px(11.))
                .text_size(px(12.))
                .cursor_pointer()
                .child(label.to_string())
        };

        let lib_card = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(14.))
            .gap(px(10.))
            .child(
                v_flex()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(format!("当前储存库 · {lib_name}")),
                    )
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(lib_root_display),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .when(lib_root.is_some(), |d| {
                        d.child(
                            small_btn("set:store:open-lib", "打开所在文件夹", open_lib_hover)
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(
                                        "set:store:open-lib",
                                        if *h { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |_, _: &ClickEvent, _, _| {
                                    if let Some(root) = &lib_root_click {
                                        reveal_in_file_manager(root);
                                    }
                                })),
                        )
                    })
                    .child(
                        small_btn("set:store:switch", "切换或新建储存库…", switch_hover)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("set:store:switch", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_settings();
                                this.open_welcome(true);
                                cx.notify();
                            })),
                    )
                    .child(
                        small_btn("set:store:rescan", "重新扫描", rescan_hover)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("set:store:rescan", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.show_notice("正在重新扫描储存库…".into());
                                this.bg.send(Job::Rescan);
                                cx.notify();
                            })),
                    ),
            );

        // 缓存占用：缩略图 + 索引都是可删重建的派生数据；清理绝不碰用户文件。
        let usage = self.cache_usage;
        let (usage_text, usage_detail) = match usage {
            Some(usage) if usage.total_bytes() > 0 => (
                format!("当前占用 {}", video_intake::bytes_label(usage.total_bytes())),
                format!(
                    "缩略图 {} · 索引 {}",
                    video_intake::bytes_label(usage.thumbs_bytes),
                    video_intake::bytes_label(usage.index_bytes)
                ),
            ),
            Some(_) => (
                "暂时没有缓存".to_string(),
                "缩略图会随浏览自动重建，无需手动维护".to_string(),
            ),
            None => (
                if self.cache_pending {
                    "正在统计缓存占用…".to_string()
                } else {
                    "点「刷新」查看缓存占用".to_string()
                },
                "缩略图与索引都可以随时删掉重建".to_string(),
            ),
        };
        let cache_card = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(14.))
            .gap(px(10.))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child("缩略图与缓存"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(usage_detail),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_secondary)
                            .child(usage_text),
                    ),
            )
            .child(sep(&p))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.))
                            .line_height(relative(1.5))
                            .text_color(p.text_tertiary)
                            .child("清理只会删除可重建的缩略图；剪藏文章、图片原件、高亮与批注完全不受影响。"),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap(px(8.))
                            .child(
                                small_btn(
                                    "set:store:clear",
                                    if self.cache_pending { "清理中…" } else { "一键清理缓存" },
                                    clear_hover,
                                )
                                .when(!self.cache_pending, |d| {
                                    d.on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "set:store:clear",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.clear_thumb_cache(cx);
                                    }))
                                }),
                            )
                            .child(
                                small_btn("set:store:logs", "打开日志文件夹", logs_hover)
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "set:store:logs",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.open_log_folder(cx);
                                    })),
                            ),
                    ),
            );

        let promise = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(14.))
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text)
                    .child("你的储存库就是普通文件夹"),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .line_height(relative(1.6))
                    .text_color(p.text_tertiary)
                    .child("剪藏文章、图片与批注都以普通文件保存在里面，随时可以复制、备份或整体带走；换电脑时把文件夹拷过去就能继续用。"),
            );

        v_flex()
            .gap(px(6.))
            .child(section_label("储存库", &p))
            .child(lib_card)
            .child(section_label("缓存与日志", &p))
            .child(cache_card)
            .child(promise)
    }
}
