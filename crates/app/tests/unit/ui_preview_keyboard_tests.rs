use super::{
    image_preview_arrow_step, preview_copy_allowed, preview_list_refresh_applies,
    preview_should_consume, preview_zoom_key, PreviewZoomKey,
};
use crate::keymap::KeyMods;
use crate::PreviewSource;

#[::core::prelude::v1::test]
fn external_vault_preview_copy_never_targets_gallery_items() {
    assert!(preview_copy_allowed(PreviewSource::Gallery));
    assert!(!preview_copy_allowed(PreviewSource::Quiet));
}

#[::core::prelude::v1::test]
fn library_query_refresh_does_not_reconcile_external_repo_detail() {
    // 外部搜索定位进入仓库并打开 Quiet 详情后，主库 Query 回包不得按主库列表下标关闭详情。
    assert!(preview_list_refresh_applies(PreviewSource::Gallery));
    assert!(!preview_list_refresh_applies(PreviewSource::Quiet));
}

#[::core::prelude::v1::test]
fn closing_fade_does_not_consume_keys() {
    assert!(preview_should_consume(false));
    assert!(!preview_should_consume(true));
}

#[::core::prelude::v1::test]
fn zoom_shortcuts_support_cmd_equals_minus_and_actual_key_everywhere() {
    // Cmd/Ctrl + = / - 必须生效（三处入口统一走这张映射表）。
    assert_eq!(preview_zoom_key("=", true), Some(PreviewZoomKey::In));
    assert_eq!(preview_zoom_key("+", true), Some(PreviewZoomKey::In));
    assert_eq!(preview_zoom_key("-", true), Some(PreviewZoomKey::Out));
    assert_eq!(preview_zoom_key("_", true), Some(PreviewZoomKey::Out));
    // 裸键同样支持。
    assert_eq!(preview_zoom_key("=", false), Some(PreviewZoomKey::In));
    assert_eq!(preview_zoom_key("-", false), Some(PreviewZoomKey::Out));
    // 1 切 1:1，0 复位适应，Cmd+0 切换。
    assert_eq!(preview_zoom_key("1", false), Some(PreviewZoomKey::Actual));
    assert_eq!(preview_zoom_key("1", true), Some(PreviewZoomKey::Actual));
    assert_eq!(preview_zoom_key("0", false), Some(PreviewZoomKey::ResetFit));
    assert_eq!(preview_zoom_key("0", true), Some(PreviewZoomKey::ToggleActual));
    assert_eq!(preview_zoom_key("escape", false), None);
}

#[::core::prelude::v1::test]
fn image_preview_arrows_switch_only_on_bare_left_right() {
    let bare = KeyMods::default();
    assert_eq!(image_preview_arrow_step("left", bare), Some(-1));
    assert_eq!(image_preview_arrow_step("right", bare), Some(1));
    assert_eq!(image_preview_arrow_step("up", bare), None);
    assert_eq!(image_preview_arrow_step("down", bare), None);
    assert_eq!(image_preview_arrow_step("escape", bare), None);
    for mods in [
        KeyMods { shift: true, ..bare },
        KeyMods { alt: true, ..bare },
        KeyMods { control: true, ..bare },
        KeyMods { platform: true, ..bare },
    ] {
        assert_eq!(image_preview_arrow_step("left", mods), None);
        assert_eq!(image_preview_arrow_step("right", mods), None);
    }
}
