//! 纯净阅读图片灯箱入口参数传递回归测试。

use std::collections::HashMap;
use std::path::PathBuf;

use super::{image_preview_step_index, preview_fallback_for};

#[::core::prelude::v1::test]
fn reader_image_preview_fallback_uses_trimmed_dest_override() {
    let mut overrides = HashMap::new();
    let frame = PathBuf::from("cache/first-frame.jpg");
    overrides.insert("files/inline/a.gif".to_string(), frame.clone());
    assert_eq!(
        preview_fallback_for(&overrides, " files/inline/a.gif "),
        Some(frame)
    );
    assert_eq!(preview_fallback_for(&overrides, "files/inline/missing.gif"), None);
}


#[::core::prelude::v1::test]
fn image_preview_step_wraps_like_quicklook() {
    // 与快看 preview_step 一致：首尾环绕，单图 / 越界 / 空序列不切。
    assert_eq!(image_preview_step_index(0, 3, 1), Some(1));
    assert_eq!(image_preview_step_index(1, 3, 1), Some(2));
    assert_eq!(image_preview_step_index(2, 3, 1), Some(0));
    assert_eq!(image_preview_step_index(0, 3, -1), Some(2));
    assert_eq!(image_preview_step_index(2, 3, -1), Some(1));
    assert_eq!(image_preview_step_index(0, 1, 1), None);
    assert_eq!(image_preview_step_index(0, 0, -1), None);
    assert_eq!(image_preview_step_index(3, 3, 1), None);
    assert_eq!(image_preview_step_index(1, 3, 0), None);
}
