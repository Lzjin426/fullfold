//! 文章剪藏媒体去重、EXIF/日期落盘与视频「仅登记未下载」语义回归。

use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::{
    AttachedVideoPayload, Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload,
    CaptureSource, Exif, Fullfold,
};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use sha2::{Digest, Sha256};

fn jpeg(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    let pixels: Vec<u8> = color
        .iter()
        .copied()
        .cycle()
        .take((width * height * 3) as usize)
        .collect();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 88)
        .write_image(&pixels, width, height, ExtendedColorType::Rgb8)
        .unwrap();
    bytes
}

fn png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    let pixels: Vec<u8> = color
        .iter()
        .copied()
        .cycle()
        .take((width * height * 4) as usize)
        .collect();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[((b[0] & 0b11) << 4 | b[1] >> 4) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((b[1] & 0b1111) << 2 | b[2] >> 6) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b[2] & 0b111111) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", base64(bytes))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn item_dir_of(root: &Path, id: &str) -> PathBuf {
    for year in fs::read_dir(root).unwrap().flatten() {
        if !year.file_type().unwrap().is_dir() {
            continue;
        }
        for month in fs::read_dir(year.path()).unwrap().flatten() {
            if !month.file_type().unwrap().is_dir() {
                continue;
            }
            for entry in fs::read_dir(month.path()).unwrap().flatten() {
                if entry.file_name().to_string_lossy().starts_with("cap_")
                    && entry.path().join("item.json").is_file()
                {
                    let json: serde_json::Value =
                        serde_json::from_slice(&fs::read(entry.path().join("item.json")).unwrap())
                            .unwrap();
                    if json["id"].as_str() == Some(id) {
                        return entry.path();
                    }
                }
            }
        }
    }
    panic!("找不到条目目录 {id}");
}

fn files_with_sha(dir: &Path, sha: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![dir.join("files")];
    while let Some(path) = stack.pop() {
        let Ok(entries) = fs::read_dir(&path) else {
            continue;
        };
        for entry in entries.flatten() {
            let entry_path = entry.path();
            if entry_path.is_dir() {
                stack.push(entry_path);
                continue;
            }
            let Ok(bytes) = fs::read(&entry_path) else {
                continue;
            };
            if sha256_hex(&bytes) == sha {
                found.push(
                    entry_path
                        .strip_prefix(dir)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    found.sort();
    found
}

fn video_capture_payload(cover_url: &str, share_url: &str, cover_bytes: &[u8]) -> CapturePayload {
    let page_url = "https://www.bilibili.com/video/BV1dedupe/";
    let markdown = format!(
        "<video data-ff-id=\"v1\" poster=\"{cover_url}\"></video>\n\n视频简介正文。"
    );
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>视频标题</title></head><body>\
         <h1>视频标题</h1><img src=\"{cover_url}\"><img src=\"{share_url}\"><p>视频简介正文。</p></body></html>"
    );
    let encode = data_url("image/jpeg", cover_bytes);
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: page_url.to_string(),
            title: "视频标题".to_string(),
            site: "bilibili.com".to_string(),
            author: Some("茶咩cc".to_string()),
            published_at: Some("2026-12-22".to_string()),
            excerpt: Some("视频简介".to_string()),
            private_url: None,
        },
        images: vec![
            CaptureImage {
                url: cover_url.to_string(),
                alt: "视频封面".to_string(),
                role: "cover".to_string(),
                data_base64: Some(encode.clone()),
                exif: Some(Exif {
                    camera: Some("NIKON 1 V1".to_string()),
                    lens: None,
                    taken_at: None,
                    iso: Some(640),
                    aperture: Some("f/2.8".to_string()),
                    shutter: Some("1/200 s".to_string()),
                    focal: Some("50 mm".to_string()),
                }),
                ..CaptureImage::default()
            },
            CaptureImage {
                url: share_url.to_string(),
                alt: "分享封面".to_string(),
                role: "inline".to_string(),
                data_base64: Some(encode),
                ..CaptureImage::default()
            },
        ],
        article: Some(CaptureArticle {
            markdown,
            html,
            text: "视频简介正文。".to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        videos: vec![AttachedVideoPayload {
            id: Some("v1".to_string()),
            source_key: Some(format!("bilibili:{cover_url}")),
            page_url: page_url.to_string(),
            media_url: None,
            poster: Some(cover_url.to_string()),
            poster_data_base64: None,
            platform: Some("bilibili".to_string()),
            duration_ms: Some(158_000),
            width: Some(1920),
            height: Some(1080),
            expected_bytes: None,
            is_gif: false,
        }],
        ..CapturePayload::default()
    }
}

#[test]
fn article_capture_dedupes_cover_and_video_poster_and_persists_exif_date() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let cover_url = "https://i1.hdslb.com/bfs/archive/cover.jpg";
    let share_url = "https://i1.hdslb.com/bfs/archive/share-cover.jpg";
    let cover_bytes = jpeg(1920, 1080, [200, 60, 40]);
    let cover_sha = sha256_hex(&cover_bytes);
    let payload = video_capture_payload(cover_url, share_url, &cover_bytes);

    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1, "{:?}", report.failed);
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    let id = report.items[0].clone();
    let dir = item_dir_of(&library, &id);

    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap();
    assert_eq!(json["title"], "视频标题");
    assert_eq!(json["author"], "茶咩cc");
    assert_eq!(json["published_at"], "2026-12-22");
    assert_eq!(json["exif"]["camera"], "NIKON 1 V1");
    assert_eq!(json["exif"]["iso"], 640);
    assert_eq!(json["exif"]["aperture"], "f/2.8");
    assert_eq!(json["exif"]["shutter"], "1/200 s");
    assert_eq!(json["exif"]["focal"], "50 mm");
    assert!(json["exif"].get("lens").is_none());
    let stored_exif = backend.exif(&id).unwrap();
    assert_eq!(stored_exif.camera.as_deref(), Some("NIKON 1 V1"));
    assert_eq!(stored_exif.iso, Some(640));

    // 仅登记型视频：没有本地播放文件，bytes=0 且 file/content 身份为空。
    let item = backend.item(&id).unwrap();
    assert_eq!(item.videos.len(), 1);
    let video = &item.videos[0];
    assert_eq!(video.id, "v1");
    assert_eq!(video.file, None);
    assert_eq!(video.bytes, 0);
    assert_eq!(video.content_sha256, None);
    assert_eq!(video.content_bytes, None);
    assert_eq!(video.platform, "bilibili");
    assert_eq!(video.duration_ms, 158_000);
    let poster_rel = video.poster.as_deref().expect("视频应复用本地封面路径");
    assert!(dir.join(poster_rel).is_file(), "视频封面必须可显示：{poster_rel}");
    let cover_rel = item.cover.as_deref().expect("条目封面应存在");
    assert_eq!(cover_rel, poster_rel, "同一张封面只保留一个规范路径");

    // 同一 SHA 的封面只落盘一份：cover、inline 重复图与 videos 目录不再各存一份。
    let same_content = files_with_sha(&dir, &cover_sha);
    assert_eq!(same_content, vec![cover_rel.to_string()], "{same_content:?}");
    assert!(!dir.join("files/inline").exists(), "重复内联图不应落盘");
    assert!(!dir.join("files/videos/v1.jpg").exists(), "视频封面不应再复制一份");

    // 仅被 `<video poster>` 引用的封面由 item.cover / videos[].poster 记录，
    // 不再混进 inline_images（与公众号「未在正文引用不落 inline_images」同一口径）。
    assert!(
        item.inline_images.is_empty(),
        "未以 Markdown 图片语法引用的封面不应进 inline_images：{:?}",
        item.inline_images
    );
    assert_eq!((item.width, item.height), (1920, 1080));

    let markdown = fs::read_to_string(dir.join("files/content.md")).unwrap();
    assert!(
        markdown.contains(&format!("poster=\"{cover_rel}\"")),
        "正文 poster 应指向规范封面文件：{markdown}"
    );
    let snapshot = fs::read_to_string(dir.join("files/snapshot.html")).unwrap();
    assert!(!snapshot.contains(cover_url), "快照远程地址应改写为本地：{snapshot}");
    assert!(!snapshot.contains(share_url), "共享图远程地址应改写为本地：{snapshot}");
    assert!(snapshot.contains("cover.jpg"), "快照应引用本地封面：{snapshot}");
    assert!(
        !snapshot.contains("share-cover"),
        "同一字节的分享图不应留下额外引用：{snapshot}"
    );

    // 中途状态：仍是「仅登记元数据/封面」，绝不报告可播放。
    let state = backend.video_state(&id).unwrap();
    assert!(!state.ready, "仅登记条目不得 ready");
    assert!(state.file.is_none(), "不得凭空给出播放文件");
    assert_eq!(state.bytes, 0);
}

#[test]
fn zero_byte_video_file_is_not_ready() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let poster = data_url("image/png", &png(8, 8, [30, 120, 220, 255]));
    let outcome = backend
        .save_video_clipping(&fullfold_core::video::VideoClippingRequest {
            page_url: "https://www.bilibili.com/video/BV1zero/".to_string(),
            title: "零字节视频".to_string(),
            poster: Some(poster),
            platform: Some("bilibili".to_string()),
            duration_ms: Some(10_000),
            ..Default::default()
        })
        .unwrap();
    let dir = item_dir_of(&library, &outcome.id);
    let legacy_video = dir.join("files/original.mp4");
    fs::create_dir_all(legacy_video.parent().unwrap()).unwrap();
    fs::write(&legacy_video, b"").unwrap();
    let state = backend.video_state(&outcome.id).unwrap();
    assert!(!state.ready, "0 字节空文件不得当已下载可播放");
    assert_eq!(state.bytes, 0);

    fs::write(&legacy_video, b"fake-video-bytes").unwrap();
    let state = backend.video_state(&outcome.id).unwrap();
    assert!(state.ready, "真实非空视频文件应恢复可播放");
    assert_eq!(state.bytes, b"fake-video-bytes".len() as u64);
}
