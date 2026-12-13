use crate::media_sniff::{avif_is_animated, webp_is_animated};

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
