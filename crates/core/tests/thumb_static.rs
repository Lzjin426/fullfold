//! 动图（多帧 GIF）缩略图必须是静态首帧，避免列表把整段动画解码进内存。

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, Rgba, RgbaImage};
use fullfold_core::{Backend, Fullfold, ImportSource};

fn unique_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "fullfold-thumb-{tag}-{}-{nanos}",
        std::process::id()
    ))
}

/// 生成 4 帧、每帧颜色不同的 GIF。
fn animated_gif() -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut bytes);
        encoder.set_repeat(Repeat::Infinite).expect("set repeat");
        let frames: Vec<Frame> = (0..4)
            .map(|index| {
                let color = Rgba([(index as u8) * 60, 40, 90, 255]);
                Frame::from_parts(
                    RgbaImage::from_pixel(96, 64, color),
                    0,
                    0,
                    Delay::from_numer_denom_ms(120, 1),
                )
            })
            .collect();
        encoder.encode_frames(frames).expect("encode gif");
    }
    bytes
}

#[test]
fn animated_gif_thumbnail_is_single_frame_jpeg() {
    let dir = unique_dir("gif");
    let backend = Fullfold::open(&dir).expect("打开测试库");
    let report = backend
        .import(
            vec![ImportSource::Bytes {
                bytes: animated_gif(),
                filename: "cover.gif".to_string(),
            }],
            &mut |_| {},
        )
        .expect("导入 GIF");
    assert_eq!(report.imported, 1, "{report:?}");
    let id = report.imported_ids[0].clone();

    // 原图仍是多帧 GIF，列表/文章卡不应直接加载它。
    let original = backend.original_path(&id).expect("原图路径");
    let original_bytes = fs::read(&original).expect("读取原图");
    assert_eq!(&original_bytes[..3], b"GIF", "原图应保持 GIF");
    let decoded = image::load_from_memory(&original_bytes).expect("解码原图");
    drop(decoded);

    let thumb = backend.thumbnail(&id, 512).expect("生成缩略图");
    assert_eq!(
        thumb.extension().and_then(|e| e.to_str()),
        Some("jpg"),
        "缩略图必须是静态 JPEG：{}",
        thumb.display()
    );
    let bytes = fs::read(&thumb).expect("读取缩略图");
    assert_eq!(&bytes[..2], &[0xFF, 0xD8], "JPEG magic");
    let thumb_image = image::load_from_memory(&bytes).expect("解码缩略图");
    assert!(thumb_image.width() <= 512 && thumb_image.height() <= 512);
    assert_eq!(thumb_image.width(), 96);
    assert_eq!(thumb_image.height(), 64);

    let _ = fs::remove_dir_all(&dir);
}
