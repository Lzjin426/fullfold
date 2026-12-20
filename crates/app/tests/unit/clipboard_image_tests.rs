use super::{PREVIEW_MAX_PX, prepare, sha256_hex};

fn encode_sample(width: u32, height: u32, format: image::ImageFormat) -> Vec<u8> {
    let mut rgba = image::RgbaImage::new(width, height);
    for (x, y, pixel) in rgba.enumerate_pixels_mut() {
        *pixel = image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255]);
    }
    let dynamic = image::DynamicImage::ImageRgba8(rgba);
    let mut bytes = Vec::new();
    dynamic
        .write_to(&mut std::io::Cursor::new(&mut bytes), format)
        .unwrap();
    bytes
}

#[::core::prelude::v1::test]
fn prepare_preserves_original_bytes_and_reads_dimensions() {
    let original = encode_sample(64, 40, image::ImageFormat::Png);
    let prepared = prepare(original.clone()).unwrap();
    assert_eq!(prepared.bytes, original, "原图字节必须逐字节保留");
    assert_eq!(prepared.fingerprint, sha256_hex(&original));
    assert_eq!(prepared.ext, "png");
    assert_eq!((prepared.width, prepared.height), (64, 40));
    assert_eq!(prepared.byte_len, original.len() as u64);

    let preview = image::load_from_memory(&prepared.preview_png).unwrap();
    assert_eq!((preview.width(), preview.height()), (64, 40));
}

#[::core::prelude::v1::test]
fn large_image_preview_is_bounded_but_original_untouched() {
    let original = encode_sample(300, 150, image::ImageFormat::Png);
    let prepared = prepare(original.clone()).unwrap();
    assert_eq!(prepared.bytes, original);
    assert_eq!((prepared.width, prepared.height), (300, 150));
    let preview = image::load_from_memory(&prepared.preview_png).unwrap();
    assert!(preview.width() <= PREVIEW_MAX_PX && preview.height() <= PREVIEW_MAX_PX);
    assert_eq!((preview.width(), preview.height()), (128, 64));
}

#[::core::prelude::v1::test]
fn bmp_clipboard_bytes_keep_bmp_extension_and_lossless_original() {
    let original = encode_sample(32, 24, image::ImageFormat::Bmp);
    let prepared = prepare(original.clone()).unwrap();
    assert_eq!(prepared.ext, "bmp");
    assert_eq!(prepared.bytes, original);
    assert_eq!((prepared.width, prepared.height), (32, 24));
}

#[::core::prelude::v1::test]
fn empty_and_text_clipboard_payloads_are_not_images() {
    assert!(prepare(Vec::new()).is_err());
    assert!(prepare(b"https://example.com/image.png".to_vec()).is_err());
    assert!(prepare(b"just some text".to_vec()).is_err());
}

#[::core::prelude::v1::test]
fn fingerprint_is_stable_and_content_sensitive() {
    let first = encode_sample(8, 8, image::ImageFormat::Png);
    let second = encode_sample(9, 8, image::ImageFormat::Png);
    assert_eq!(sha256_hex(&first), sha256_hex(&first));
    assert_ne!(sha256_hex(&first), sha256_hex(&second));
}
