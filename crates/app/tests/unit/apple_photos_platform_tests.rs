use super::*;

fn png_with_chunks(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, payload) in chunks {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(*kind);
        out.extend_from_slice(payload);
    }
    out
}

fn webp_bytes(animated: bool) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    body.extend_from_slice(b"VP8X");
    body.extend_from_slice(&10u32.to_le_bytes());
    body.push(if animated { 0x02 } else { 0x00 });
    body.extend_from_slice(&[0u8; 9]);
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn avif_bytes(animated: bool) -> Vec<u8> {
    let brand = if animated { b"avis" } else { b"mif1" };
    let mut out = vec![0u8, 0, 0, 24];
    out.extend_from_slice(b"ftyp");
    out.extend_from_slice(b"avif");
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(brand);
    out.extend_from_slice(&[0, 0, 0, 0]);
    out
}

#[::core::prelude::v1::test]
fn live_photo_subtype_bit_is_classified_without_screenshot_confusion() {
    assert!(is_live_photo_subtypes(PHOTO_SUBTYPE_LIVE));
    assert!(is_live_photo_subtypes(PHOTO_SUBTYPE_LIVE | PHOTO_SUBTYPE_SCREENSHOT));
    assert!(!is_live_photo_subtypes(PHOTO_SUBTYPE_SCREENSHOT));
    assert!(!is_live_photo_subtypes(0));
    assert!(is_screenshot_subtypes(PHOTO_SUBTYPE_SCREENSHOT));
}

#[::core::prelude::v1::test]
fn gif_webp_apng_originals_are_preserved_not_transcoded() {
    let gif = b"GIF89a....";
    let action = classify_animated_original("clip.GIF", gif).expect("gif");
    assert_eq!(action, AnimatedOriginalAction::PreserveBytes { kind: AnimatedOriginalKind::Gif });
    assert_eq!(preserved_import_filename("clip.GIF", action), "clip.gif");

    let animated_webp = webp_bytes(true);
    let action = classify_animated_original("sticker.webp", &animated_webp).expect("webp");
    assert_eq!(action, AnimatedOriginalAction::PreserveBytes { kind: AnimatedOriginalKind::WebP });
    assert!(
        classify_animated_original("static.webp", &webp_bytes(false)).is_none(),
        "静态 WebP 不应误判为动图原件"
    );

    let apng = png_with_chunks(&[(b"acTL", &[0u8; 8]), (b"IDAT", &[0u8; 4])]);
    let action = classify_animated_original("motion.apng", &apng).expect("apng");
    assert_eq!(action, AnimatedOriginalAction::PreserveBytes { kind: AnimatedOriginalKind::Apng });
    assert_eq!(preserved_import_filename("motion.apng", action), "motion.png");
    let png = png_with_chunks(&[(b"IDAT", &[0u8; 4])]);
    assert!(classify_animated_original("still.png", &png).is_none());
}

#[::core::prelude::v1::test]
fn animated_avif_is_flagged_as_needing_modern_static_preview() {
    let action = classify_animated_original("live.avif", &avif_bytes(true)).expect("anim avif");
    assert_eq!(
        action,
        AnimatedOriginalAction::NeedsModernPreview { kind: AnimatedOriginalKind::Avif }
    );
    assert_eq!(action.import_ext(), "avif");
    assert!(classify_animated_original("still.avif", &avif_bytes(false)).is_none());
}

#[::core::prelude::v1::test]
fn live_photo_plan_pairs_photo_and_companion_mov() {
    let plan = live_photo_import_plan("folder/IMG_0001.HEIC");
    assert_eq!(plan.photo_filename, "IMG_0001.HEIC");
    assert_eq!(plan.companion_video_filename, "IMG_0001.mov");
    let plan = live_photo_import_plan("无扩展名");
    assert_eq!(plan.photo_filename, "无扩展名.jpg");
    assert_eq!(plan.companion_video_filename, "无扩展名.mov");
}

#[cfg(not(target_os = "macos"))]
#[::core::prelude::v1::test]
fn non_macos_live_photo_interfaces_are_safe_stubs() {
    assert!(!is_live_photo("does-not-exist"));
    let dest = std::env::temp_dir().join("fullfold-apple-live-test.mov");
    let outcome = export_live_photo_video("does-not-exist", &dest, None);
    assert!(matches!(outcome, ThumbOutcome::CloudOnly));
}
