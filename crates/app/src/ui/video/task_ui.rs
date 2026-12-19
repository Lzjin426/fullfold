//! 视频任务链共享界面：文章内原位状态行 + 右下 318px 展开任务卡。
//!
//! 对应主稿场景 36/37/77/78/79：状态行提供行内动作，任务卡沿用现有通知/浮卡配色与
//! 共享按钮原语，承载下载中 / 失败（网络·登录·失效·其它）/ 下载完成与主次按钮。

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::AppView;
use crate::bg::Job;
use crate::palette::{Palette, RADIUS_CONTROL, RADIUS_NOTIFICATION, alpha_mul};
use crate::ui::video::labels::{
    classify_failure, done_card_message, done_card_title, done_play_label, done_status_label,
    failure_card_message, failure_card_title, failure_opens_page, failure_status_label,
    stopped_status_label, working_card_detail, working_status_label,
};
use crate::ui::video::orb_state::{DownloadOrbTask, DownloadOrbTaskStatus};
use crate::ui::widgets::{TextButtonKind, icon_el, popup_shadow, text_button};

/// 文章内原位状态行模型（由 reader_video 现场状态推导）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InlineVideoStatusModel {
    Working {
        downloaded: u64,
        total: Option<u64>,
        phase: &'static str,
        cancelling: bool,
    },
    Failed {
        reason: String,
        source_url: Option<String>,
    },
    Stopped,
    Done {
        file: Option<PathBuf>,
    },
}

fn status_action_button(p: Palette, id: String, label: String, accent: bool) -> Stateful<Div> {
    let probe_key = id.clone();
    div()
        .id(id)
        .relative()
        .when_some(super::dev_probe(&probe_key), |d, probe| d.child(probe))
        .flex_shrink_0()
        .h(px(27.))
        .px(px(7.))
        .rounded(px(RADIUS_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(12.))
        .text_color(if accent { p.accent } else { p.text_secondary })
        .hover(|s| s.bg(p.hover).text_color(if accent { p.accent } else { p.text }))
        .child(label)
}

/// 文章内原位视频下方的 `videoStatus` 状态行（正在下载 / 断网 / 登录 / 失效 / 已中断 / 完成）。
pub(crate) fn render_inline_video_status_row(
    p: Palette,
    model: InlineVideoStatusModel,
    item_id: &str,
    video_id: &str,
    is_first_video: bool,
    block_w: f32,
    weak: WeakEntity<AppView>,
) -> Stateful<Div> {
    let icon;
    let label;
    let mut actions: Vec<Stateful<Div>> = Vec::new();
    let id = item_id.to_string();
    let vid = video_id.to_string();
    match model {
        InlineVideoStatusModel::Working {
            downloaded,
            total,
            phase,
            cancelling,
        } => {
            icon = IconName::Download;
            label = working_status_label(downloaded, total, phase, cancelling);
            if !cancelling {
                let (weak_c, cid, cvid) = (weak.clone(), id.clone(), vid.clone());
                actions.push(
                    status_action_button(
                        p,
                        format!("vstatus:cancel:{id}:{vid}"),
                        crate::i18n::t("取消下载").to_string(),
                        true,
                    )
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        let _ = weak_c.update(cx, |app, cx| {
                            app.open_video_cancel_confirm(
                                cid.clone(),
                                cvid.clone(),
                                is_first_video,
                                cx,
                            );
                        });
                    }),
                );
            }
        }
        InlineVideoStatusModel::Failed { reason, source_url } => {
            let kind = classify_failure(&reason);
            icon = IconName::CircleAlert;
            label = failure_status_label(&kind);
            if failure_opens_page(&kind)
                && let Some(url) = source_url
            {
                let weak_o = weak.clone();
                actions.push(
                    status_action_button(
                        p,
                        format!("vstatus:open:{id}:{vid}"),
                        crate::i18n::t("打开原网页").to_string(),
                        true,
                    )
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        let _ = weak_o.update(cx, |app, cx| {
                            app.bg.send(Job::OpenUrl(url.clone()));
                            cx.notify();
                        });
                    }),
                );
            }
            let (weak_r, rid, rvid) = (weak.clone(), id.clone(), vid.clone());
            actions.push(
                status_action_button(
                    p,
                    format!("vstatus:retry:{id}:{vid}"),
                    crate::i18n::t("重试").to_string(),
                    true,
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    let _ = weak_r.update(cx, |app, cx| {
                        app.start_video_download_at(
                            rid.clone(),
                            Some(rvid.clone()),
                            false,
                            true,
                            cx,
                        );
                    });
                }),
            );
        }
        InlineVideoStatusModel::Stopped => {
            icon = IconName::CircleAlert;
            label = stopped_status_label();
            let (weak_r, rid, rvid) = (weak.clone(), id.clone(), vid.clone());
            actions.push(
                status_action_button(
                    p,
                    format!("vstatus:retry:{id}:{vid}"),
                    crate::i18n::t("重试").to_string(),
                    true,
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    let _ = weak_r.update(cx, |app, cx| {
                        app.start_video_download_at(
                            rid.clone(),
                            Some(rvid.clone()),
                            false,
                            true,
                            cx,
                        );
                    });
                }),
            );
        }
        InlineVideoStatusModel::Done { file } => {
            icon = IconName::CircleCheck;
            label = done_status_label();
            let (weak_p, pid, pvid) = (weak.clone(), id.clone(), vid.clone());
            actions.push(
                status_action_button(
                    p,
                    format!("vstatus:play:{id}:{vid}"),
                    done_play_label(),
                    true,
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    let _ = weak_p.update(cx, |app, cx| {
                        if crate::snapshot_webview::video_webview_supported() {
                            app.activate_inline_video(pid.clone(), pvid.clone(), cx);
                        } else if let Some(path) = file.clone() {
                            app.bg.send(Job::OpenPath(path));
                            cx.notify();
                        }
                    });
                }),
            );
        }
    }
    let mut row = h_flex()
        .id(ElementId::Name(format!("vstatus:{id}:{vid}").into()))
        .w(px(block_w))
        .max_w_full()
        .items_center()
        .gap(px(8.))
        .pt(px(7.))
        .pb(px(9.))
        .mb(px(13.))
        .border_b_1()
        .border_color(p.divider)
        .text_size(px(12.))
        .line_height(relative(1.6))
        .text_color(p.text_secondary)
        .child(icon_el(icon, 15., p.text_secondary))
        .child(div().flex_1().min_w(px(0.)).child(label));
    for btn in actions {
        row = row.child(btn);
    }
    row
}

/// 任务卡按钮壳：沿用共享 text_button 配色与尺寸（悬停由调用方挂监听）。
fn card_button(
    p: &Palette,
    key: &str,
    kind: TextButtonKind,
    hover: f32,
    label: String,
) -> Stateful<Div> {
    text_button(p, key, kind, hover)
        .relative()
        .when_some(super::dev_probe(key), |d, probe| d.child(probe))
        .h(px(30.))
        .px(px(13.))
        .cursor_pointer()
        .child(label)
}

impl AppView {
    /// 右下 318px 展开任务卡（下载中 / 失败四类 / 下载完成），每张卡对应一个真实任务。
    pub(crate) fn render_video_task_card(
        &mut self,
        task: &DownloadOrbTask,
        idx: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let status = task.status.clone();
        let is_active = task.is_active();
        let is_done = matches!(status, DownloadOrbTaskStatus::Done);
        let cancelling = self
            .video
            .download_for(&task.item_id, &task.video_id, task.is_first_video)
            .is_some_and(|dl| dl.cancelling);
        let failure_kind = match &status {
            DownloadOrbTaskStatus::Failed(reason) => Some(classify_failure(reason)),
            _ => None,
        };

        let (title_text, message) = if let Some(kind) = &failure_kind {
            (failure_card_title(kind), failure_card_message(kind))
        } else if is_done {
            (done_card_title(), done_card_message(&task.title))
        } else {
            (
                crate::i18n::t("正在下载视频").to_string(),
                task.title.clone(),
            )
        };

        let mut card = v_flex()
            .id(ElementId::Name(
                format!("vtask:{}:{}:{idx}", task.item_id, task.video_id).into(),
            ))
            .w(px(318.))
            .p(px(16.))
            .rounded(px(RADIUS_NOTIFICATION))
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
                    .mt(px(6.))
                    .text_size(px(13.))
                    .line_height(relative(1.55))
                    .text_color(p.text_secondary)
                    .when(is_active, |d| {
                        d.overflow_hidden().whitespace_nowrap().text_ellipsis()
                    })
                    .child(message),
            );

        if is_active {
            // 只按真实 downloaded / total 画进度；总量未知时画空轨道（不确定态），绝不写假百分比。
            let frac = crate::ui::video::labels::real_percent(task.downloaded, task.total)
                .map(|v| (v as f32 / 100.0).clamp(0.0, 1.0));
            let detail = working_card_detail(task.downloaded, task.total, cancelling);
            let mut track = div()
                .mt(px(14.))
                .w_full()
                .h(px(4.))
                .rounded(px(4.))
                .bg(alpha_mul(p.text_tertiary, 0.30))
                .overflow_hidden();
            if let Some(frac) = frac {
                track = track.child(
                    div()
                        .h_full()
                        .w(relative(frac))
                        .rounded(px(4.))
                        .bg(p.accent),
                );
            }
            card = card
                .child(track)
                .child(
                    div()
                        .mt(px(7.))
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .child(detail),
                );

            let key_base = format!("{}:{}:{idx}", task.item_id, task.video_id);
            let mut footer = h_flex()
                .w_full()
                .mt(px(12.))
                .gap(px(8.))
                .items_center()
                .justify_end();
            let collapse_key = format!("vtask:collapse:{key_base}");
            let collapse_hover = self.hover_value(&collapse_key);
            let collapse_hover_key = collapse_key.clone();
            footer = footer.child(
                card_button(
                    &p,
                    &collapse_key,
                    TextButtonKind::Secondary,
                    collapse_hover,
                    crate::i18n::t("收起").to_string(),
                )
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.set_hover_target(&collapse_hover_key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.video.orb.dismiss_card();
                    cx.notify();
                })),
            );
            if !cancelling {
                let cancel_key = format!("vtask:cancel:{key_base}");
                let cancel_hover = self.hover_value(&cancel_key);
                let cancel_hover_key = cancel_key.clone();
                let (cid, cvid, first) = (
                    task.item_id.clone(),
                    task.video_id.clone(),
                    task.is_first_video,
                );
                footer = footer.child(
                    card_button(
                        &p,
                        &cancel_key,
                        TextButtonKind::Primary,
                        cancel_hover,
                        crate::i18n::t("中断下载").to_string(),
                    )
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        this.set_hover_target(&cancel_hover_key, if *hovered { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_video_cancel_confirm(cid.clone(), cvid.clone(), first, cx);
                    })),
                );
            }
            card = card.child(footer);
        } else if let Some(kind) = failure_kind {
            let source = self.resolve_video_source_url(&task.item_id, &task.video_id);
            let key_base = format!("{}:{}:{idx}", task.item_id, task.video_id);
            let mut footer = h_flex()
                .w_full()
                .mt(px(14.))
                .gap(px(8.))
                .items_center()
                .justify_end();
            // 稍后：只收起任务卡，不抹掉失败记录；小球可再次展开、原位行仍可重试。
            let later_key = format!("vtask:later:{key_base}");
            let later_hover = self.hover_value(&later_key);
            let later_hover_key = later_key.clone();
            footer = footer.child(
                card_button(
                    &p,
                    &later_key,
                    TextButtonKind::Secondary,
                    later_hover,
                    crate::i18n::t("稍后").to_string(),
                )
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.set_hover_target(&later_hover_key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.video.orb.dismiss_card();
                    cx.notify();
                })),
            );
            let opens_page = failure_opens_page(&kind);
            // 链接失效 / 登录受限主按钮打开原网页；网络中断与其它原因主按钮重试。
            let retry_primary = !(opens_page && source.is_some());
            if let Some(url) = source {
                let open_key = format!("vtask:open:{key_base}");
                let open_hover = self.hover_value(&open_key);
                let open_hover_key = open_key.clone();
                let open_kind = if opens_page {
                    TextButtonKind::Primary
                } else {
                    TextButtonKind::Secondary
                };
                footer = footer.child(
                    card_button(
                        &p,
                        &open_key,
                        open_kind,
                        open_hover,
                        crate::i18n::t("打开原网页").to_string(),
                    )
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        this.set_hover_target(&open_hover_key, if *hovered { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.bg.send(Job::OpenUrl(url.clone()));
                        cx.notify();
                    })),
                );
            }
            let retry_key = format!("vtask:retry:{key_base}");
            let retry_hover = self.hover_value(&retry_key);
            let retry_hover_key = retry_key.clone();
            let (rid, rvid) = (task.item_id.clone(), task.video_id.clone());
            let retry_vid = (!rvid.is_empty()).then_some(rvid.clone());
            let retry_kind = if retry_primary {
                TextButtonKind::Primary
            } else {
                TextButtonKind::Secondary
            };
            footer = footer.child(
                card_button(
                    &p,
                    &retry_key,
                    retry_kind,
                    retry_hover,
                    crate::i18n::t("重试").to_string(),
                )
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.set_hover_target(&retry_hover_key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.start_video_download_at(
                        rid.clone(),
                        retry_vid.clone(),
                        false,
                        true,
                        cx,
                    );
                })),
            );
            card = card.child(footer);
        } else if is_done {
            let key_base = format!("{}:{}:{idx}", task.item_id, task.video_id);
            let mut footer = h_flex()
                .w_full()
                .mt(px(14.))
                .gap(px(8.))
                .items_center()
                .justify_end();
            let collapse_key = format!("vtask:collapse:{key_base}");
            let collapse_hover = self.hover_value(&collapse_key);
            let collapse_hover_key = collapse_key.clone();
            footer = footer.child(
                card_button(
                    &p,
                    &collapse_key,
                    TextButtonKind::Secondary,
                    collapse_hover,
                    crate::i18n::t("收起").to_string(),
                )
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.set_hover_target(&collapse_hover_key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.video.orb.dismiss_card();
                    cx.notify();
                })),
            );
            let play_key = format!("vtask:play:{key_base}");
            let play_hover = self.hover_value(&play_key);
            let play_hover_key = play_key.clone();
            let (id, vid) = (task.item_id.clone(), task.video_id.clone());
            footer = footer.child(
                card_button(
                    &p,
                    &play_key,
                    TextButtonKind::Primary,
                    play_hover,
                    done_play_label(),
                )
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.set_hover_target(&play_hover_key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.video.orb.dismiss_card();
                    this.jump_to_video_article(id.clone(), vid.clone(), true, window, cx);
                })),
            );
            card = card.child(footer);
        }
        card
    }
}
