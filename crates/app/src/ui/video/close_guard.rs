//! 中断确认弹窗：下载中关闭窗口拦截 + 主动取消下载共用一套外观与文案。
//!
//! 对应主稿场景 38「退出确认」：标题「中断这次下载？」、正文按真实进度提示
//! 「已下载 42%。中断后文章和封面会保留。」；安全默认「继续下载」（Esc/Enter 留在软件）
//! 与红色危险「中断下载」。

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::AppView;
use crate::api::ItemId;
use crate::palette::RADIUS_DIALOG;
use crate::state::video::VideoCancelConfirm;
use crate::ui::shared::modal_shell;
use crate::ui::video::labels::interrupt_copy;
use crate::ui::widgets::{TextButtonKind, popup_shadow, text_button};

impl AppView {
    /// 打开「下载中关闭窗口」拦截弹窗（展示当前活跃任务标题与真实进度）。
    pub(crate) fn open_video_close_guard(&mut self, cx: &mut Context<Self>) {
        let count = self.video.active_download_count().max(1);
        self.video.cancel_confirm = None;
        self.video.close_guard_open = true;
        self.video.close_guard_count = count;
        self.dismiss_transient_overlays();
        cx.notify();
    }

    /// 打开主动取消下载的确认弹窗（复用中断确认外观，不触发退出流程）。
    pub(crate) fn open_video_cancel_confirm(
        &mut self,
        item_id: ItemId,
        video_id: String,
        is_first_video: bool,
        cx: &mut Context<Self>,
    ) {
        let task = self
            .video
            .task_for(&item_id, &video_id, is_first_video)
            .cloned();
        let title = task
            .as_ref()
            .map(|t| t.title.clone())
            .unwrap_or_else(|| self.video_item_title(&item_id));
        let (downloaded, total) = task
            .as_ref()
            .map(|t| (t.downloaded, t.total))
            .or_else(|| {
                self.video
                    .download_for(&item_id, &video_id, is_first_video)
                    .map(|dl| (dl.downloaded, dl.total))
            })
            .unwrap_or((0, None));
        self.video.cancel_confirm = Some(VideoCancelConfirm {
            item_id,
            video_id,
            is_first_video,
            title,
            downloaded,
            total,
        });
        self.video.close_guard_count = 1;
        self.video.close_guard_open = true;
        self.dismiss_transient_overlays();
        cx.notify();
    }

    /// 确认中断当前下载（仅取消目标任务，不关闭窗口）。
    pub(crate) fn confirm_video_cancel(&mut self, cx: &mut Context<Self>) {
        let Some(cf) = self.video.cancel_confirm.take() else {
            return;
        };
        self.video.close_guard_open = false;
        self.video.close_guard_count = 0;
        self.cancel_video_download_at(&cf.item_id, &cf.video_id, cf.is_first_video, cx);
        cx.notify();
    }

    /// 留在软件继续下载 / 继续下载（安全默认：Esc / Enter / 点击主按钮均走此路径）。
    pub(crate) fn dismiss_video_close_guard(&mut self, cx: &mut Context<Self>) {
        if self.video.close_guard_aborting {
            return;
        }
        if self.video.cancel_confirm.take().is_some() {
            self.video.close_guard_open = false;
            self.video.close_guard_count = 0;
            cx.notify();
            return;
        }
        self.video.close_guard_open = false;
        self.on_video_guard_dismissed(cx);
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

    /// 后台清理完成后解除下载拦截，再交统一退出协调器决定放行或继续等待/取消；
    /// 绝不无条件移除窗口（保存失败已取消退出时清理完成不能误关窗口）。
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
        cx.notify();
        self.advance_exit_gate(false, window, cx);
    }

    /// 渲染中断确认弹窗（退出保护或主动取消下载；无目标时返回 `None`）。
    pub fn render_video_close_guard(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.video.close_guard_open {
            return None;
        }
        let p = self.palette;
        let aborting = self.video.close_guard_aborting;
        let cancel_confirm = self.video.cancel_confirm.clone();
        // 主动取消单条只按该槽位计数；退出保护按即时活跃任务集合同步数量与进度，绝不复用旧计数。
        let live_tasks: Vec<(u64, Option<u64>)> = self
            .video
            .orb
            .tasks
            .iter()
            .filter(|t| t.is_active())
            .map(|t| {
                let fact = self
                    .video
                    .downloads
                    .iter()
                    .find(|((id, vid), _)| {
                        id == &t.item_id && (vid == &t.video_id || t.is_first_video && vid.is_empty())
                    })
                    .map(|(_, dl)| (dl.downloaded, dl.total));
                fact.unwrap_or((t.downloaded, t.total))
            })
            .collect();
        let tasks: Vec<(u64, Option<u64>)> = if let Some(cf) = cancel_confirm.as_ref() {
            vec![(cf.downloaded, cf.total)]
        } else if !live_tasks.is_empty() {
            live_tasks
        } else {
            self.video
                .downloads
                .values()
                .map(|dl| (dl.downloaded, dl.total))
                .collect()
        };
        let count = if cancel_confirm.is_some() {
            1
        } else {
            tasks.len().max(1)
        };
        if !aborting {
            self.video.close_guard_count = count;
        }
        let (title_text, body_text) = if aborting {
            (
                crate::i18n::t("正在清理退出…").to_string(),
                crate::i18n::t("正在中止后台下载并清理未完成的临时文件，完成后会自动退出。")
                    .to_string(),
            )
        } else {
            interrupt_copy(count, &tasks)
        };

        let stay_key = "vguard:stay";
        let quit_key = "vguard:quit";
        let stay_hover = self.hover_value(stay_key);
        let quit_hover = self.hover_value(quit_key);

        let footer = if aborting {
            h_flex()
                .w_full()
                .pt(px(14.))
                .items_center()
                .justify_end()
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.text_secondary)
                        .child(crate::i18n::t("正在清理退出…")),
                )
        } else {
            let continue_btn = text_button(&p, stay_key, TextButtonKind::Secondary, stay_hover)
                .relative()
                .when_some(super::dev_probe(stay_key), |d, probe| d.child(probe))
                .h(px(30.))
                .px(px(14.))
                .border_2()
                .border_color(p.accent)
                .cursor_pointer()
                .child(crate::i18n::t("继续下载"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(stay_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.dismiss_video_close_guard(cx);
                }));

            let abort_btn = text_button(&p, quit_key, TextButtonKind::Danger, quit_hover)
                .relative()
                .when_some(super::dev_probe(quit_key), |d, probe| d.child(probe))
                .h(px(30.))
                .px(px(14.))
                .cursor_pointer()
                .child(crate::i18n::t("中断下载"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(quit_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    if this.video.cancel_confirm.is_some() {
                        this.confirm_video_cancel(cx);
                    } else {
                        this.abort_video_downloads_and_close(window, cx);
                    }
                }));

            h_flex()
                .w_full()
                .pt(px(14.))
                .gap(px(8.))
                .items_center()
                .justify_end()
                .child(continue_btn)
                .child(abort_btn)
        };

        let card = v_flex()
            .id("vguard:card")
            .w(px(360.))
            .px(px(22.))
            .pt(px(20.))
            .pb(px(18.))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(title_text),
            )
            .child(
                div()
                    .mt(px(7.))
                    .mb(px(14.))
                    .text_size(px(13.))
                    .line_height(relative(1.65))
                    .text_color(p.text_secondary)
                    .child(body_text),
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
