//! 纯净阅读图片灯箱入口参数传递回归测试。

use std::collections::HashMap;
use std::path::PathBuf;

use super::preview_fallback_for;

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

