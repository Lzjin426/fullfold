use std::path::Path;

use crate::media_sniff::{
    AnimatedKind, AnimationState, animation_state_bytes, avif_is_animated, is_animated_image_file,
    png_has_actl, sniff_animated_bytes, webp_is_animated,
};

fn webp_with_chunks(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(b"WEBP");
    for (tag, payload) in chunks {
        body.extend_from_slice(*tag);
        body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        body.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

#[::core::prelude::v1::test]
fn static_webp_is_not_animated() {
    // 有损单帧：只有 VP8 块。
    let bytes = webp_with_chunks(&[(b"VP8 ", &[0u8; 32])]);
    assert_eq!(webp_is_animated(&bytes), Some(false));
    // 无损单帧：VP8L。
    let bytes = webp_with_chunks(&[(b"VP8L", &[0u8; 20])]);
    assert_eq!(webp_is_animated(&bytes), Some(false));
    // VP8X 扩展头但动画位为 0：仍是静态图。
    let bytes = webp_with_chunks(&[(b"VP8X", &[0u8; 10]), (b"VP8 ", &[0u8; 8])]);
    assert_eq!(webp_is_animated(&bytes), Some(false));
}

#[::core::prelude::v1::test]
fn animated_webp_detected_by_flag_or_chunks() {
    // VP8X 动画位（bit1）置位。
    let mut flags = [0u8; 10];
    flags[0] = 0x02;
    let bytes = webp_with_chunks(&[(b"VP8X", &flags), (b"ANIM", &[0u8; 6])]);
    assert_eq!(webp_is_animated(&bytes), Some(true));
    // 即使扩展头缺失，ANMF 帧块也直接判动图。
    let bytes = webp_with_chunks(&[(b"ANMF", &[0u8; 16])]);
    assert_eq!(webp_is_animated(&bytes), Some(true));
}

#[::core::prelude::v1::test]
fn demo_asset_webp_is_static_but_gif_stays_animated() {
    // 网页演示虚拟路径没有本地文件：静态 WebP 原图按静态处理，不再误降级为缩略图。
    assert!(!is_animated_image_file(
        Path::new("demo-assets/showcase/images/foo.webp"),
        "webp"
    ));
    // GIF / APNG 扩展名恒为动图，不受虚拟路径影响。
    assert!(is_animated_image_file(
        Path::new("demo-assets/showcase/images/foo.gif"),
        "gif"
    ));
}

#[::core::prelude::v1::test]
fn missing_desktop_webp_falls_back_to_animated() {
    // 桌面端本地路径读不到文件时仍保守按动图处理，避免灯箱打不开。
    assert!(is_animated_image_file(
        Path::new("C:/nonexistent/a.webp"),
        "webp"
    ));
}

#[::core::prelude::v1::test]
fn non_webp_and_truncated_headers_report_unknown() {
    assert_eq!(webp_is_animated(b"RIFF....WAVE"), None);
    assert_eq!(webp_is_animated(b"RIFF"), None);
    assert_eq!(webp_is_animated(&webp_with_chunks(&[])), None);
}

fn avif_with_brands(brands: &[&[u8; 4]]) -> Vec<u8> {
    let mut ftyp_payload = Vec::new();
    ftyp_payload.extend_from_slice(b"avif"); // major brand
    ftyp_payload.extend_from_slice(&0u32.to_be_bytes()); // minor version
    for brand in brands {
        ftyp_payload.extend_from_slice(*brand);
    }
    let mut out = Vec::new();
    out.extend_from_slice(&((ftyp_payload.len() + 8) as u32).to_be_bytes());
    out.extend_from_slice(b"ftyp");
    out.extend_from_slice(&ftyp_payload);
    out
}

#[::core::prelude::v1::test]
fn static_and_animated_avif_are_distinguished_by_brand() {
    let still = avif_with_brands(&[b"mif1", b"miaf"]);
    assert_eq!(avif_is_animated(&still), Some(false));
    let sequence = avif_with_brands(&[b"avis", b"mif1"]);
    assert_eq!(avif_is_animated(&sequence), Some(true));
    assert_eq!(avif_is_animated(b"not-an-avif"), None);
}


fn png_with_actl() -> Vec<u8> {
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    png.extend_from_slice(&8u32.to_be_bytes());
    png.extend_from_slice(b"acTL");
    png.extend_from_slice(&[0; 8]);
    png.extend_from_slice(&[0, 0, 0, 0]);
    png
}

#[::core::prelude::v1::test]
fn png_extension_apng_is_detected_by_unified_sniff() {
    let apng = png_with_actl();
    assert!(png_has_actl(&apng));
    assert_eq!(sniff_animated_bytes(&apng), Some(AnimatedKind::Apng));
    assert_eq!(
        animation_state_bytes("png", &apng),
        AnimationState::Animated(AnimatedKind::Apng)
    );
    let static_png = [
        &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a][..],
        &13u32.to_be_bytes(),
        b"IHDR",
        &[0; 13],
        &[0, 0, 0, 0],
        &4u32.to_be_bytes(),
        b"IDAT",
        &[0; 4],
        &[0, 0, 0, 0],
    ]
    .concat();
    assert_eq!(animation_state_bytes("png", &static_png), AnimationState::Static);
    assert_eq!(sniff_animated_bytes(&static_png), None);
}

#[::core::prelude::v1::test]
fn truncated_or_unknown_container_is_unknown_not_static() {
    assert_eq!(
        animation_state_bytes("webp", b"RIFF....WEBP"),
        AnimationState::Unknown
    );
    assert_eq!(
        animation_state_bytes("png", b"\x89PNG\r\n\x1a\n"),
        AnimationState::Unknown
    );
    assert!(is_animated_image_file(Path::new("C:/nonexistent/no.webp"), "webp"));
}
