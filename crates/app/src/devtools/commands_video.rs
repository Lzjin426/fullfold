//! Video journey devtools commands (never compiled into release builds).

use super::*;

/// 处理视频全旅程视觉验收指令（`video_orb` / `video_close_guard` / `video_play` /
/// `video_lightbox` / `video_menu`）；返回是否实际执行了动作。
pub(super) fn apply_video_command(
    app: &mut AppView,
    key: &str,
    value: &str,
    cx: &mut Context<AppView>,
) -> bool {
    let mut acted = false;
    match key {
        // 视频全旅程视觉验收指令（仅 devtools 编译，绝不进正式版）。
        "video_orb" => {
            let now = web_time::Instant::now();
            match value.trim().to_ascii_lowercase().as_str() {
                "active" | "open" | "demo" => {
                    app.video.orb.clear();
                    let id1 = app.collection.items.first().map(|i| i.id.clone()).unwrap_or_else(|| "cap_v1".into());
                    let id2 = app.collection.items.get(1).map(|i| i.id.clone()).unwrap_or_else(|| id1.clone());
                    app.video.orb.start_task(id1.clone(), "v1".into(), "极简桌面动效实录.mp4".into(), true, Some(22_020_096), now);
                    app.video.orb.update_progress(&id1, "v1", "download", 14_533_263, Some(22_020_096), Some(7_130_316), now);
                    app.video.orb.start_task(id2.clone(), "v2".into(), "触控板手势录屏.mp4".into(), false, Some(15_728_640), now);
                    app.video.orb.update_progress(&id2, "v2", "download", 5_505_024, Some(15_728_640), Some(4_718_592), now);
                    app.video.orb.pinned_open = true;
                    cx.notify();
                    acted = true;
                }
                "done" => {
                    let id1 = app.collection.items.first().map(|i| i.id.clone()).unwrap_or_else(|| "cap_v1".into());
                    app.video.orb.clear();
                    app.video.orb.start_task(id1.clone(), "v1".into(), "极简桌面动效实录.mp4".into(), true, Some(22_020_096), now);
                    app.video.orb.mark_done(&id1, "v1", "v1", 22_020_096, true, now);
                    app.video.orb.pinned_open = false;
                    cx.notify();
                    acted = true;
                }
                "clear" | "off" => {
                    app.video.orb.clear();
                    cx.notify();
                    acted = true;
                }
                _ => {}
            }
        }
        "video_close_guard" => {
            match value.trim().to_ascii_lowercase().as_str() {
                "open" | "1" | "true" => {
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
                    item.effective_videos().first().map(|v| v.id.clone()).unwrap_or_else(|| "v0".into())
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
