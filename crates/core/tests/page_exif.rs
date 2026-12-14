//! 页面拍摄参数（Unsplash 等图片站）随捕获入库、并能被 `Backend::exif` 读出的回归测试。

use fullfold_core::{
    Backend, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Exif, Fullfold,
};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};

fn png_bytes(color: [u8; 4]) -> Vec<u8> {
    let pixels: Vec<u8> = color.iter().copied().cycle().take(4 * 4 * 4).collect();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, 4, 4, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

fn to_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn capture(backend: &Fullfold, url: &str, color: [u8; 4], exif: Option<Exif>) -> String {
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://unsplash.com/photos/snow-capped-mountains-Bkci_8qcdvQ".to_string(),
            title: "snow capped mountains".to_string(),
            site: "unsplash.com".to_string(),
            ..CaptureSource::default()
        },
        images: vec![CaptureImage {
            url: url.to_string(),
            alt: "山间清晨".to_string(),
            data_base64: Some(format!(
                "data:image/png;base64,{}",
                to_base64(&png_bytes(color))
            )),
            role: "cover".to_string(),
            exif,
            ..CaptureImage::default()
        }],
        ..CapturePayload::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    report.items[0].clone()
}

#[test]
fn page_exif_is_persisted_and_read_back_when_file_has_none() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let page_exif = Exif {
        camera: Some("Canon EOS 5D Mark III".to_string()),
        lens: None,
        taken_at: None,
        iso: Some(640),
        aperture: Some("f/22".to_string()),
        shutter: Some("1/200 s".to_string()),
        focal: Some("50 mm".to_string()),
    };
    let id = capture(
        &backend,
        "https://images.unsplash.com/photo-1464822759023-fed622ff2c3b?ixid=x",
        [30, 90, 200, 255],
        Some(page_exif.clone()),
    );

    // item.json 里应带上页面 exif，字段为空时不写成 `null` 噪声。
    let item_dir = backend.info().root;
    let json = walk_item_json(&item_dir, &id).expect("item.json 应存在");
    let stored = json.get("exif").expect("item.json 应含 exif");
    assert_eq!(stored.get("camera").and_then(|v| v.as_str()), Some("Canon EOS 5D Mark III"));
    assert_eq!(stored.get("iso").and_then(|v| v.as_u64()), Some(640));
    assert!(stored.get("lens").is_none(), "None 字段不应落盘");

    // PNG 本身没有 EXIF：接口读取时用页面参数补齐。
    let read = backend.exif(&id).unwrap();
    assert_eq!(read.camera, page_exif.camera);
    assert_eq!(read.iso, page_exif.iso);
    assert_eq!(read.aperture, page_exif.aperture);
    assert_eq!(read.shutter, page_exif.shutter);
    assert_eq!(read.focal, page_exif.focal);
    assert_eq!(read.lens, None);
}

#[test]
fn capture_without_page_exif_keeps_empty_state() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture(
        &backend,
        "https://images.unsplash.com/photo-plain",
        [200, 30, 40, 255],
        None,
    );
    let json = walk_item_json(&backend.info().root, &id).expect("item.json 应存在");
    assert!(json.get("exif").is_none(), "无参数时 item.json 不应出现 exif");
    let read = backend.exif(&id).unwrap();
    assert!(read.camera.is_none());
    assert!(read.aperture.is_none());
    assert!(read.iso.is_none());
}

fn walk_item_json(root: &std::path::Path, id: &str) -> Option<serde_json::Value> {
    for year in std::fs::read_dir(root).ok()? {
        let year = year.ok()?;
        if !year.file_type().ok()?.is_dir() {
            continue;
        }
        for month in std::fs::read_dir(year.path()).ok()? {
            let month = month.ok()?;
            if !month.file_type().ok()?.is_dir() {
                continue;
            }
            for entry in std::fs::read_dir(month.path()).ok()? {
                let entry = entry.ok()?;
                if !entry.file_type().ok()?.is_dir() || !entry.file_name().to_string_lossy().starts_with("cap_") {
                    continue;
                }
                let dir = entry.path();
                let text = std::fs::read(dir.join("item.json")).ok()?;
                let value: serde_json::Value = serde_json::from_slice(&text).ok()?;
                if value.get("id").and_then(|v| v.as_str()) == Some(id) {
                    return Some(value);
                }
            }
        }
    }
    None
}
