//! iCloud 照片仓库改用 Apple 正式单色标志；云端加载云朵保持不变。
use super::external_repo_icon;
use crate::ui::apple_icon::{apple_icon, APPLE_SVG};
use crate::ui::widgets::{icloud_icon, ICLOUD_OFF_SVG, ICLOUD_SVG};
use crate::palette::hex_to_hsla;
use fullfold_core::config::settings::ExternalRepoKind;

#[::core::prelude::v1::test]
fn apple_repo_uses_current_color_apple_mark_and_keeps_cloud_states() {
    let svg = std::str::from_utf8(APPLE_SVG).expect("apple svg utf8");
    assert!(svg.contains("fill=\"currentColor\""), "单色随前景着色");
    assert!(svg.contains("viewBox=\"0 0 24 24\""));
    assert!(!svg.contains("icloud"), "不是云朵图标");
    let c = hex_to_hsla("#64748B");
    let _repo = external_repo_icon(ExternalRepoKind::ApplePhotos, 16.0, c, 0.0, false);
    let _apple = apple_icon(16.0, c);
    let _cloud = icloud_icon(16.0, c);
    assert!(ICLOUD_SVG != APPLE_SVG && ICLOUD_OFF_SVG != APPLE_SVG, "云端状态仍保留云朵资源");
}
