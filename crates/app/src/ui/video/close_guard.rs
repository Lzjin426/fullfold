//! 场景 3 · 下载中关闭窗口温和拦截弹窗。
//!
//! 视觉完全对齐 Fullfold 统一弹窗与设置页克制语言（复用 `modal_shell`、`text_button`、
//! `palette`）：主选项「继续留在软件下载」，次选项「中断并退出」（触发前清理所有 `.part` 残片）。

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::AppView;
use crate::palette::{RADIUS_DIALOG, inner_border_radius};
use crate::ui::shared::modal_shell;
use crate::ui::widgets::{TextButtonKind, icon_el, popup_shadow, text_button};

impl AppView {
    /// 打开「下载中关闭窗口」温和拦截弹窗。
    pub(crate) fn open_video_close_guard(&mut self, cx: &mut Context<Self>) {
        let count = self.video.active_download_count().max(1);
        self.video.close_guard_open = true;
        self.video.close_guard_count = count;
        self.dismiss_transient_overlays();
        cx.notify();
    }

    /// 留在软件继续下载（安全默认：Esc / Enter / 点击主按钮均走此路径）。
    pub(crate) fn dismiss_video_close_guard(&mut self, cx: &mut Context<Self>) {
        if self.video.close_guard_aborting {
            return;
        }
        self.video.close_guard_open = false;
        cx.notify();
    }

    /// 中断全部在飞视频下载，进入「正在清理退出…」防重入状态；
    /// 由后台有界等待下载线程停稳并同步清理 `.video-dl` / `.download.lock` / `.part` 后放行关窗。
    pub(crate) fn abort_video_downloads_and_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active_ids) = self.video.begin_close_abort() else {
            return;
        };
        #[cfg(not(target_family = "wasm"))]
        self.close_video_pip_window(cx);
        #[cfg(not(target_family = "wasm"))]
        {
            let _ = window;
            self.bg.send(crate::bg::Job::CleanupVideoPartials(active_ids));
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = active_ids;
            self.handle_video_close_cleanup_done(true, 0, window, cx);
        }
        cx.notify();
    }

    /// 后台清理完成（或超时兜底）后解除拦截并真正移除主窗口。
    pub(crate) fn handle_video_close_cleanup_done(
        &mut self,
        all_stopped: bool,
        cleaned: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.video.close_guard_aborting {
            return;
        }
        if !all_stopped {
            crate::logging::line(
                "warn",
                &format!("video close cleanup timed out; cleaned={cleaned}"),
            );
        }
        self.video.finish_close_abort();
        #[cfg(not(target_family = "wasm"))]
        self.close_video_pip_window(cx);
        cx.notify();
        window.remove_window();
    }

    /// 渲染下载中关闭窗口温和拦截弹窗（无活跃拦截时返回 `None`）。
    pub fn render_video_close_guard(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.video.close_guard_open {
            return None;
        }
        let p = self.palette;
        let aborting = self.video.close_guard_aborting;
        let count = self
            .video
            .active_download_count()
            .max(self.video.close_guard_count)
            .max(1);
        let stay_key = "vguard:stay";
        let quit_key = "vguard:quit";
        let stay_hover = self.hover_value(stay_key);
        let quit_hover = self.hover_value(quit_key);

        let title: String = if aborting {
            crate::i18n::t("正在清理退出…").to_string()
        } else if count == 1 {
            crate::i18n::t("还有 1 个视频正在后台下载").to_string()
        } else {
            crate::i18n::tf(
                "还有 {n} 个视频正在后台下载",
                &[("n", count.to_string())],
            )
        };
        let body_text: String = if aborting {
            crate::i18n::t("正在中止后台下载并清理未完成的临时文件，完成后会自动退出。")
                .to_string()
        } else {
            crate::i18n::t("现在退出会中断正在拉取的进度并清理未完成临时文件，下次需要重新下载。")
                .to_string()
        };

        let footer = if aborting {
            h_flex()
                .w_full()
                .px(px(18.))
                .py(px(11.))
                .gap(px(8.))
                .items_center()
                .justify_end()
                .bg(p.subtle)
                .border_t_1()
                .border_color(p.divider)
                .rounded_b(px(inner_border_radius(RADIUS_DIALOG, 1.0)))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.text_secondary)
                        .child(crate::i18n::t("正在清理退出…")),
                )
        } else {
            let quit_btn = text_button(&p, quit_key, TextButtonKind::Secondary, quit_hover)
                .h(px(30.))
                .px(px(12.))
                .cursor_pointer()
                .child(crate::i18n::t("中断并退出"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(quit_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.abort_video_downloads_and_close(window, cx);
                }));

            let stay_btn = text_button(&p, stay_key, TextButtonKind::Primary, stay_hover)
                .h(px(30.))
                .px(px(14.))
                .cursor_pointer()
                .child(crate::i18n::t("继续留在软件下载"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(stay_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.dismiss_video_close_guard(cx);
                }));

            h_flex()
                .w_full()
                .px(px(18.))
                .py(px(11.))
                .gap(px(8.))
                .items_center()
                .justify_end()
                .bg(p.subtle)
                .border_t_1()
                .border_color(p.divider)
                .rounded_b(px(inner_border_radius(RADIUS_DIALOG, 1.0)))
                .child(quit_btn)
                .child(stay_btn)
        };

        let card = v_flex()
            .id("vguard:card")
            .w(px(356.))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                v_flex()
                    .px(px(20.))
                    .pt(px(18.))
                    .pb(px(14.))
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .gap(px(10.))
                            .items_center()
                            .child(
                                div()
                                    .w(px(28.))
                                    .h(px(28.))
                                    .rounded(px(8.))
                                    .bg(p.subtle)
                                    .border_1()
                                    .border_color(p.divider)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .child(icon_el(IconName::Download, 14., p.text_secondary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(relative(1.55))
                            .text_color(p.text_secondary)
                            .child(body_text),
                    ),
            )
            .child(footer);

        let mask_color = hsla(0., 0., 0., if p.is_dark { 0.52 } else { 0.28 });
        Some(
            modal_shell::frame()
                .id("vguard:backdrop")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.dismiss_video_close_guard(cx);
                    }),
                )
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(modal_shell::backdrop(mask_color))
                .child(modal_shell::centered().child(card)),
        )
    }
}
