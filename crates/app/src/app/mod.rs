mod agent_actions;
mod animation;
pub(crate) mod apple_activation;
mod apple_auto;
mod apple_filters_ops;
mod apple_live;
mod apple_photos;
mod apple_recheck_hint;
mod apple_zoom;
mod clip_images;
#[cfg(not(target_family = "wasm"))]
mod cloud_sync;
#[cfg(not(target_family = "wasm"))]
mod cloud_sync_scope;
#[cfg(not(target_family = "wasm"))]
mod cloud_sync_deploy;
#[cfg(not(target_family = "wasm"))]
mod cloud_sync_m3c;
pub(crate) mod clipboard_prompt;
mod cold_cache;
mod context_menu_flow;
mod copy_for_ai_actions;
mod crash_actions;
pub(crate) mod exit_controller;
pub(crate) mod exit_guard;
mod exit_shortcut;
pub(crate) mod external_counts;
mod external_search;
mod feedback_actions;
mod storage_actions;
pub(crate) mod folder_assign;
mod image_preview;
pub(crate) mod image_restore_feedback;
mod item_actions;
mod item_actions_trash;
mod keyboard;
pub(crate) mod keyboard_reader;
pub(crate) mod keyboard_scope;
mod keyboard_search;
pub(crate) mod key_scope;
mod layout;
mod layout_cards;
mod library;
mod log_actions;
mod live_photo;
pub(crate) mod media_notes;
pub(crate) mod media_notes_overlay;
pub(crate) mod media_notes_overlay_flow;
pub(crate) mod media_notes_persist;
pub(crate) mod media_notes_switch;
pub(crate) mod media_notes_undo;
pub(crate) mod media_notes_video;
pub(crate) mod video_ipc_pump;
mod menu_shortcuts;
mod messages_activity;
mod messages_patched;
pub(crate) mod root_keys;
pub(crate) mod reader_popout_ops;
mod messages_library;
mod messages_migration;
mod messages_obsidian;
mod messages_quiet;
mod messages_video;
mod notices_and_capture;
mod notice_actions;
mod pane_resize;
mod preview;
mod preview_detail_nav;
mod preview_keyboard;
mod preview_assets;
mod preview_media;
mod preview_navigation;
mod preview_zoom;
pub(crate) mod quick_jump;
pub(crate) mod rating;
mod reader_navigation;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod run;
mod session_end;
pub(crate) mod shortcut_actions;
mod shortcut_reset;
mod shortcut_focus;
mod standalone_video;
mod startup;
mod theme_sync;
mod thumb_paths;
mod translation_actions;
pub(crate) mod translation_helpers;
mod translation_messages;
pub(crate) mod undo_actions;
mod update;
pub(crate) mod update_restart;
mod video_actions;
mod video_manager;
mod window_render;
mod window_state;

pub(crate) use apple_photos::{CLOUD_OFFLINE_MESSAGE, PreviewImageNotice};

/// 全应用统一的界面字体族（macOS 系统字体 / Windows Segoe UI Variable / wasm Inter）。
pub(crate) fn platform_font_family() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        ".AppleSystemUIFont"
    }
    #[cfg(target_os = "windows")]
    {
        "Segoe UI Variable"
    }
    #[cfg(target_family = "wasm")]
    {
        // 随演示包分发的 Inter；CJK 由浏览器 Canvas 文本回退绘制。
        "Inter"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_family = "wasm")))]
    {
        "sans-serif"
    }
}
#[cfg(test)]
pub(crate) use standalone_video::standalone_video_page;
#[cfg(test)]
pub(crate) use video_actions::record_standalone_progress;
