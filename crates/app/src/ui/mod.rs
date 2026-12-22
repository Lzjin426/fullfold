pub(crate) mod reader_video_group;
pub(crate) mod animated_image;
pub(crate) mod apple_icon;
pub mod card_exit;
pub(crate) mod clipboard_prompt;
pub mod compare_window;
pub mod content;
#[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
pub(crate) mod controls_gallery;
pub mod detail_view;
pub mod dialog;
pub mod empty_clips;
pub mod empty_state;
pub mod image_pick;
pub mod image_viewer;
pub mod inspector;
pub mod media_notes;
pub mod media_notes_panel;
pub mod menu;
pub mod metrics;
pub mod notifications;
pub mod obsidian_picker;
pub mod onboarding;
pub mod onboarding_guide;
pub mod onboarding_new;
pub mod onboarding_switch;
pub mod overlay;
pub(crate) mod preview_fx;
#[path = "quiet_gallery/mod.rs"]
pub mod quiet_gallery_view;
pub mod quiet_modal;
pub mod quiet_repo_picker;
pub mod quiet_versions_modal;
pub mod reader_blocks;
pub mod reader_inline_html;
#[path = "reader/mod.rs"]
pub mod reader_pane;
pub mod reader_video;
pub mod search_panel;
pub mod select;
#[path = "settings/mod.rs"]
pub mod settings_modal;
pub mod shared;
pub mod shortcuts;
pub mod sidebar;
pub mod skeleton;
pub mod toolbar;
pub(crate) mod toolbar_chips;
pub(crate) mod thumb_layers;
pub(crate) mod visible_range_probe;
mod tooltip;
pub mod update_badge;
pub mod video;
pub mod widgets;

#[cfg(test)]
#[path = "../../tests/unit/ui_audit_tests.rs"]
mod audit_tests;
