//! Video journey devtools commands (never compiled into release builds).
//!
//! 除打开/关闭等跳转指令外，`video_demo` 系列只向状态机注入**演示用合成任务**
//! （固定字节数/固定原因），用于隔离真窗口截图与交互取证；它不代表真实网络下载，
//! 报告中会明确标注「状态注入」。真实下载/失败链走隔离引擎脚本另行验证。

use super::*;
use crate::api::ItemId;

fn demo_slot(app: &AppView, idx: usize) -> Option<(ItemId, String, String, bool)> {
    let clip_item = app.clip_reader.as_ref().and_then(|c| c.item.clone());
    if idx == 0 {
        if let Some(item) = clip_item.as_ref() {
            let vid = item
                .effective_videos()
                .first()
                .map(|v| v.id.clone())
                .unwrap_or_else(|| "v0".into());
            let title = app.video_item_title(&item.id);
            return Some((item.id.clone(), vid, title, true));
        }
        let summary = app.collection.items.first()?;
        let title = app.video_item_title(&summary.id);
        return Some((summary.id.clone(), "v0".into(), title, true));
    }
    if let Some(summary) = app.collection.items.get(idx) {
        return Some((summary.id.clone(), "v0".into(), summary.title.clone(), true));
    }
    if let Some(item) = clip_item.as_ref() {
        let vids = item.effective_videos();
        if let Some(slot) = vids.get(idx) {
            let first = vids.first().is_some_and(|v| v.id == slot.id);
            let title = app.video_item_title(&item.id);
            return Some((item.id.clone(), slot.id.clone(), title, first));
        }
    }
    None
}

fn clear_tasks(app: &mut AppView) {
    app.video.downloads.clear();
    app.video.failures.clear();
    app.video.stopped.clear();
    app.video.completed.clear();
    app.video.orb.clear();
    app.video.cancel_confirm = None;
    app.video.close_guard_open = false;
    app.video.close_guard_count = 0;
    app.video.close_guard_aborting = false;
    app.video.allow_close_with_downloads = false;
}

fn push_active(
    app: &mut AppView,
    id: &ItemId,
    vid: &str,
    title: &str,
    is_first: bool,
    downloaded: u64,
    total: Option<u64>,
    phase: &'static str,
    now: web_time::Instant,
) {
    app.video.downloads.insert(
        (id.clone(), vid.to_string()),
        crate::VideoDlUi {
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            downloaded,
            total,
            speed_bps: if phase == "download" {
                Some(4_718_592)
            } else {
                None
            },
            phase,
            cancelling: false,
            auto_play: false,
        },
    );
    app.video.orb.start_task(
        id.clone(),
        vid.to_string(),
        title.to_string(),
        is_first,
        total,
        now,
    );
    if phase != "resolve" {
        app.video.orb.update_progress(
            id,
            vid,
            phase,
            downloaded,
            total,
            if phase == "download" {
                Some(4_718_592)
            } else {
                None
            },
            now,
        );
    }
}

/// 处理视频全旅程视觉验收指令（`video_orb` / `video_demo` / `video_close_guard` /
/// `video_play` / `video_lightbox` / `video_menu`）；返回是否实际执行了动作。
pub(super) fn apply_video_command(
    app: &mut AppView,
    key: &str,
    value: &str,
    cx: &mut Context<AppView>,
) -> bool {
    let mut acted = false;
    match key {
        // 视频全旅程视觉验收指令（仅 devtools 编译，绝不进正式版）。
        "video_orb" | "video_demo" => {
            let now = web_time::Instant::now();
            let v = value.trim().to_ascii_lowercase();
            match v.as_str() {
                "active" | "open" | "demo" | "active:known" => {
                    clear_tasks(app);
                    if let Some((id, vid, title, first)) = demo_slot(app, 0) {
                        const TOTAL: u64 = 31_457_280;
                        const GOT: u64 = 13_212_058;
                        push_active(
                            app,
                            &id,
                            &vid,
                            &title,
                            first,
                            GOT,
                            Some(TOTAL),
                            "download",
                            now,
                        );
                        app.video.note_download_started();
                        app.video.orb.show_card();
                        app.refresh_video_ui(cx);
                        acted = true;
                    }
                }
                "active:unknown" => {
                    clear_tasks(app);
                    if let Some((id, vid, title, first)) = demo_slot(app, 0) {
                        push_active(
                            app,
                            &id,
                            &vid,
                            &title,
                            first,
                            8_808_039,
                            None,
                            "download",
                            now,
                        );
                        app.video.note_download_started();
                        app.video.orb.show_card();
                        app.refresh_video_ui(cx);
                        acted = true;
                    }
                }
                "active:resolve" => {
                    clear_tasks(app);
                    if let Some((id, vid, title, first)) = demo_slot(app, 0) {
                        push_active(app, &id, &vid, &title, first, 0, None, "resolve", now);
                        app.video.note_download_started();
                        app.video.orb.show_card();
                        app.refresh_video_ui(cx);
                        acted = true;
                    }
                }
                "active:multi" => {
                    clear_tasks(app);
                    let mut any = false;
                    if let Some((id, vid, title, first)) = demo_slot(app, 0) {
                        push_active(
                            app,
                            &id,
                            &vid,
                            &title,
                            first,
                            13_212_058,
                            Some(31_457_280),
                            "download",
                            now,
                        );
                        any = true;
                    }
                    if let Some((id, vid, title, first)) = demo_slot(app, 1) {
                        push_active(
                            app,
                            &id,
                            &vid,
                            &title,
                            first,
                            3_145_728,
                            Some(15_728_640),
                            "download",
                            now,
                        );
                        any = true;
                    }
                    if any {
                        app.video.note_download_started();
                        app.video.orb.show_card();
                        app.refresh_video_ui(cx);
                        acted = true;
                    }
                }
                "done" => {
                    clear_tasks(app);
                    if let Some((id, vid, title, first)) = demo_slot(app, 0) {
                        let bytes = app
                            .clip_reader
                            .as_ref()
                            .and_then(|c| c.item.as_ref())
                            .and_then(|i| i.effective_videos().into_iter().find(|s| s.id == vid))
                            .map(|s| s.bytes)
                            .unwrap_or(31_457_280);
                        app.video.orb.start_task(
                            id.clone(),
                            vid.clone(),
                            title,
                            first,
                            Some(bytes),
                            now,
                        );
                        app.video
                            .orb
                            .mark_done(&id, &vid, &vid, bytes, false, now);
                        app.video.mark_completed(&id, &vid);
                        app.video.orb.show_card();
                        app.refresh_video_ui(cx);
                        acted = true;
                    }
                }
                "failed" | "failed:network" | "failed:login" | "failed:expired" | "failed:other" => {
                    clear_tasks(app);
                    if let Some((id, vid, title, first)) = demo_slot(app, 0) {
                        const TOTAL: u64 = 31_457_280;
                        const GOT: u64 = 13_212_058;
                        let reason = match v.as_str() {
                            "failed:login" => {
                                crate::i18n::t(crate::video_intake::VIDEO_LOGIN_REQUIRED_HINT)
                                    .to_string()
                            }
                            "failed:expired" => {
                                crate::i18n::t(crate::video_intake::VIDEO_LINK_EXPIRED_HINT)
                                    .to_string()
                            }
                            "failed:other" => crate::i18n::t(
                                "视频引擎未安装：到 设置 → 高级 → 视频下载引擎 一键安装，或从本地文件导入后重试。",
                            )
                            .to_string(),
                            _ => crate::i18n::t(
                                "网络中断或站点无响应：检查网络（或代理设置）后重试。",
                            )
                            .to_string(),
                        };
                        app.video
                            .orb
                            .start_task(id.clone(), vid.clone(), title, first, Some(TOTAL), now);
                        app.video.orb.update_progress(
                            &id,
                            &vid,
                            "download",
                            GOT,
                            Some(TOTAL),
                            None,
                            now,
                        );
                        app.video
                            .orb
                            .mark_failed(&id, &vid, reason.clone(), now);
                        app.video.failures.insert((id, vid), reason);
                        app.video.orb.show_card();
                        app.refresh_video_ui(cx);
                        acted = true;
                    }
                }
                "finish_cancel" => {
                    let keys: Vec<(ItemId, String)> = app
                        .video
                        .downloads
                        .iter()
                        .filter(|(_, dl)| {
                            dl.cancelling
                                || dl.cancel.load(std::sync::atomic::Ordering::Relaxed)
                        })
                        .map(|((id, vid), _)| (id.clone(), vid.clone()))
                        .collect();
                    for (id, vid) in keys {
                        app.handle_video_download_done(
                            id,
                            vid,
                            Err(crate::i18n::t("已取消下载").to_string()),
                            true,
                            cx,
                        );
                    }
                    acted = true;
                }
                "clear" | "off" | "reset" => {
                    clear_tasks(app);
                    app.refresh_video_ui(cx);
                    acted = true;
                }
                "reset_all" => {
                    app.video.reset_for_library();
                    cx.notify();
                    acted = true;
                }
                _ => {}
            }
        }
        "video_close_guard" => {
            match value.trim().to_ascii_lowercase().as_str() {
                "open" | "1" | "true" => {
                    app.video.close_guard_count = 1;
                    app.open_video_close_guard(cx);
                    acted = true;
                }
                "open_multi" => {
                    app.video.close_guard_count = 2;
                    app.open_video_close_guard(cx);
                    acted = true;
                }
                "close" | "0" | "false" => {
                    app.dismiss_video_close_guard(cx);
                    acted = true;
                }
                _ => {}
            }
        }
        "video_play" => {
            if let Some(clip) = app.clip_reader.as_ref()
                && let Some(item) = clip.item.as_ref()
            {
                let vid = if value.trim().is_empty() || value == "first" {
                    item.effective_videos()
                        .first()
                        .map(|v| v.id.clone())
                        .unwrap_or_else(|| "v0".into())
                } else {
                    value.trim().to_string()
                };
                app.activate_inline_video(item.id.clone(), vid, cx);
                acted = true;
            }
        }
        "video_lightbox" => {
            match value.trim().to_ascii_lowercase().as_str() {
                "open" | "1" | "true" => {
                    if let Some(clip) = app.clip_reader.as_ref()
                        && let Some(item) = clip.item.as_ref()
                        && let Some(v) = item.effective_videos().first()
                    {
                        app.open_video_lightbox(item.id.clone(), v.id.clone(), None, cx);
                        acted = true;
                    }
                }
                "close" | "0" | "false" => {
                    app.close_video_lightbox(None, cx);
                    acted = true;
                }
                _ => {}
            }
        }
        "video_menu" => {
            if let Some(clip) = app.clip_reader.as_ref()
                && let Some(item) = clip.item.as_ref()
                && let Some(v) = item.effective_videos().first()
            {
                let pos = point(px((app.viewport_w * 0.62).max(480.0)), px(260.0));
                app.open_inline_video_context_menu(item.id.clone(), v.id.clone(), true, pos, cx);
                acted = true;
            }
        }
        _ => {}
    }
    acted
}
