use super::*;

fn meta_carrier(payload: &str) -> String {
    let hex: String = payload.bytes().map(|b| format!("{b:02x}")).collect();
    format!("{}{hex}", IMAGE_META_MARK)
}

#[::core::prelude::v1::test]
fn decodes_image_meta_carrier_and_keeps_malformed_alt() {
    let alt = meta_carrier(
        r#"{"alt":"Docs","w":120,"h":28,"l":1}"#,
    );
    let (text, meta) = split_image_alt(&alt);
    assert_eq!(text, "Docs");
    let meta = meta.expect("carrier meta");
    assert_eq!(meta.width, Some(ImageLength::Px(120.0)));
    assert_eq!(meta.height, Some(ImageLength::Px(28.0)));
    assert!(meta.linked);

    let pct = meta_carrier(r#"{"alt":"logo","wp":50,"h":112}"#);
    let (text, meta) = split_image_alt(&pct);
    assert_eq!(text, "logo");
    let meta = meta.expect("pct meta");
    assert_eq!(meta.width, Some(ImageLength::Pct(50.0)));
    assert_eq!(meta.height, Some(ImageLength::Px(112.0)));
    assert!(!meta.linked);

    // 损坏载体按原 alt 回退，绝不丢图。
    let broken = format!("{IMAGE_META_MARK}zz");
    assert_eq!(split_image_alt(&broken), (broken.clone(), None));
    assert_eq!(split_image_alt("普通图片"), ("普通图片".to_string(), None));
}

#[::core::prelude::v1::test]
fn target_size_keeps_badge_compact_and_honors_explicit_attributes() {
    // 宽度不超列宽、保持比例：徽章不再被拉成整行。
    let badge = ImageMeta::default();
    assert_eq!(
        image_target_size(Some(&badge), Some((120.0, 28.0)), 700.0),
        Some((120.0, Some(28.0)))
    );
    // 显式 width=400 → 400，纵向按原图比例；超过列宽时等比收缩。
    let width_meta = ImageMeta {
        width: Some(ImageLength::Px(400.0)),
        ..Default::default()
    };
    assert_eq!(
        image_target_size(Some(&width_meta), Some((1200.0, 600.0)), 700.0),
        Some((400.0, Some(200.0)))
    );
    assert_eq!(
        image_target_size(Some(&width_meta), Some((1200.0, 600.0)), 320.0),
        Some((320.0, Some(160.0)))
    );
    // 显式 height=120 → 按比例算宽；百分比宽度按内容列宽换算。
    let height_meta = ImageMeta {
        height: Some(ImageLength::Px(120.0)),
        ..Default::default()
    };
    assert_eq!(
        image_target_size(Some(&height_meta), Some((240.0, 120.0)), 700.0),
        Some((240.0, Some(120.0)))
    );
    let pct_meta = ImageMeta {
        width: Some(ImageLength::Pct(52.0)),
        ..Default::default()
    };
    assert_eq!(
        image_target_size(Some(&pct_meta), Some((700.0, 350.0)), 700.0),
        Some((364.0, Some(182.0)))
    );
    // 无显式尺寸的小图按自然尺寸，不放大到列宽。
    assert_eq!(
        image_target_size(None, Some((200.0, 40.0)), 700.0),
        Some((200.0, Some(40.0)))
    );
}
