use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::reader_frames::hydrate;
use crate::reader_images::{
    ReaderImageResolver, ResolvedImage, StaticSourceChoice, clickable_image_path,
    static_source_choice,
};

fn temp_case(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "fullfold-overlay-reader-{name}-{}-{}",
        std::process::id(),
        web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&base).expect("mkdir");
    base
}

fn write_gif(path: &Path) {
    let mut bytes = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new_with_speed(&mut bytes, 10);
        let frame = image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]));
        encoder
            .encode_frame(image::Frame::new(frame))
            .expect("encode gif frame");
    }
    std::fs::write(path, bytes).expect("write gif");
}

#[::core::prelude::v1::test]
fn overlay_reader_shows_static_first_frame_for_animated_gif() {
    let base = temp_case("gif");
    let dir = base.join("item");
    let cache = base.join("cache");
    std::fs::create_dir_all(dir.join("files")).expect("mkdir files");
    write_gif(&dir.join("files/loop.gif"));

    // 尚无预处理映射：动图原件绝不能直连 GPUI，安全静态图源回退透明占位。
    let raw = ReaderImageResolver::new(Some(dir.clone()), HashMap::new());
    assert!(matches!(
        raw.resolve("files/loop.gif"),
        ResolvedImage::Local(path) if path.ends_with("loop.gif")
    ));
    assert_eq!(
        static_source_choice(&raw, "files/loop.gif"),
        StaticSourceChoice::Placeholder,
        "动图原件不得直连静态图片源"
    );

    // 旧叠层打开后经共享 reader_frames 预处理：动图目标解析到静态首帧 JPEG。
    let overrides = hydrate("![loop](files/loop.gif)", &dir, &cache);
    let first_frame = overrides
        .get("files/loop.gif")
        .expect("static first frame override")
        .clone();
    assert!(first_frame.is_file());
    let resolver = ReaderImageResolver::new(Some(dir.clone()), overrides);
    assert_eq!(
        static_source_choice(&resolver, "files/loop.gif"),
        StaticSourceChoice::Local(first_frame),
        "旧叠层动图必须显示预处理后的清晰首帧"
    );
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn remote_placeholder_override_is_not_clickable() {
    let mut overrides = HashMap::new();
    overrides.insert(
        "https://example.com/a.jpg".to_string(),
        PathBuf::from("C:/cache/remote-placeholder.jpg"),
    );
    let resolver =
        ReaderImageResolver::new(Some(PathBuf::from("C:/library/items/cap_a")), overrides);
    assert_eq!(
        clickable_image_path(&resolver, "https://example.com/a.jpg"),
        None,
        "远程占位映射不得被当作可点击的本地图片"
    );
}
