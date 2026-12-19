//! Devtools-only video/task state snapshot (kept out of state.rs line budget).

pub(super) fn video_tasks_json(app: &crate::AppView) -> serde_json::Value {
    let v = &app.video;
    serde_json::json!({
        "card_open": v.orb.card_open,
        "tasks": v.orb.tasks.iter().map(|t| serde_json::json!({
            "item_id": t.item_id,
            "video_id": t.video_id,
            "title": t.title,
            "status": match &t.status {
                crate::ui::video::orb_state::DownloadOrbTaskStatus::Resolving => "resolve".to_string(),
                crate::ui::video::orb_state::DownloadOrbTaskStatus::Downloading => "downloading".to_string(),
                crate::ui::video::orb_state::DownloadOrbTaskStatus::Finalizing => "finalize".to_string(),
                crate::ui::video::orb_state::DownloadOrbTaskStatus::Done => "done".to_string(),
                crate::ui::video::orb_state::DownloadOrbTaskStatus::Failed(r) => format!("failed:{r}"),
            },
            "percent": t.percent,
            "downloaded": t.downloaded,
            "total": t.total,
            "speed_bps": t.speed_bps,
        })).collect::<Vec<_>>(),
        "downloads": v.downloads.iter().map(|((i, vid), dl)| serde_json::json!({
            "item_id": i,
            "video_id": vid,
            "downloaded": dl.downloaded,
            "total": dl.total,
            "phase": dl.phase,
            "cancelling": dl.cancelling,
            "cancel_flag": dl.cancel.load(std::sync::atomic::Ordering::Relaxed),
            "percent": dl.percent(),
        })).collect::<Vec<_>>(),
        "failures": v.failures.iter().map(|((i, vid), r)| serde_json::json!({"item_id": i, "video_id": vid, "reason": r})).collect::<Vec<_>>(),
        "stopped": v.stopped.iter().map(|(i, vid)| serde_json::json!([i, vid])).collect::<Vec<_>>(),
        "completed": v.completed.iter().map(|(i, vid)| serde_json::json!([i, vid])).collect::<Vec<_>>(),
        "cancel_confirm": v.cancel_confirm.as_ref().map(|c| serde_json::json!({
            "item_id": c.item_id, "video_id": c.video_id, "is_first_video": c.is_first_video,
            "downloaded": c.downloaded, "total": c.total,
        })),
        "close_guard_open": v.close_guard_open,
        "close_guard_count": v.close_guard_count,
        "close_guard_aborting": v.close_guard_aborting,
        "allow_close_with_downloads": v.allow_close_with_downloads,
        "active_video": v.active_video.as_ref().map(|(i, vid)| serde_json::json!([i, vid])),
        "playback": {
            "playing": v.playback_playing,
            "sec": v.playback_sec,
            "duration_ms": v.playback_duration_ms,
        },
        "lightbox": v.lightbox.as_ref().map(|(i, vid)| serde_json::json!([i, vid])),
        "muted": app.settings.video_muted,
        "volume": app.settings.video_volume,
        "orb_phase": match v.orb.visual_phase(web_time::Instant::now()) {
            crate::ui::video::orb_state::OrbVisualPhase::Hidden => serde_json::json!("hidden"),
            crate::ui::video::orb_state::OrbVisualPhase::Active { avg_percent, .. } => serde_json::json!({"active": avg_percent}),
            crate::ui::video::orb_state::OrbVisualPhase::Error { failed_count, total_count } => serde_json::json!({"error": {"failed_count": failed_count, "total_count": total_count}}),
            crate::ui::video::orb_state::OrbVisualPhase::AllDone { alpha, .. } => serde_json::json!({"all_done": alpha}),
        },
    })
}
