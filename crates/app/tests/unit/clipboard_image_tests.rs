use super::{
    ClipboardImageInput, PREVIEW_MAX_PX, dib_to_bmp, pick_image_file, prepare, prepare_input,
    sha256_hex, source_id_file,
};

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


/// 构造 4×4 32bpp 自底向上 DIB：`header` 与 `compression` 对齐到常见剪贴板发布形态。
fn sample_dib(header_size: usize, compression: u32, with_extra_masks: usize) -> Vec<u8> {
    fn put_u32(buf: &mut [u8], off: usize, value: u32) {
        if off + 4 <= buf.len() {
            buf[off..off + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    let width = 4u32;
    let height = 4u32;
    let mut dib = vec![0u8; header_size + with_extra_masks];
    put_u32(&mut dib, 0, header_size as u32);
    put_u32(&mut dib, 4, width);
    put_u32(&mut dib, 8, height);
    dib[12..14].copy_from_slice(&1u16.to_le_bytes());
    dib[14..16].copy_from_slice(&32u16.to_le_bytes());
    put_u32(&mut dib, 16, compression);
    put_u32(&mut dib, 20, width * height * 4);
    // V4/V5 头掩码内嵌在头结构里；Info(40) 头掩码紧跟头之后。
    let mask_base = if header_size >= 52 { 40 } else { header_size };
    for (i, mask) in [0x00FF_0000u32, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000]
        .iter()
        .enumerate()
    {
        put_u32(&mut dib, mask_base + i * 4, *mask);
    }
    for _ in 0..(width * height) {
        dib.extend_from_slice(&[0, 0, 255, 255]); // BGRA 红色（自底向上）
    }
    dib
}

#[::core::prelude::v1::test]
fn dib_info_bitfields_and_rgb_convert_to_decodable_bmp() {
    // GIF/PNG 已覆盖常见新应用；这里覆盖只给 CF_DIB 的旧应用。
    let info_bf = sample_dib(40, 3, 12);
    let bmp = dib_to_bmp(&info_bf).expect("Info+BI_BITFIELDS 应能转 BMP");
    assert_eq!(u32::from_le_bytes(bmp[10..14].try_into().unwrap()), 66);
    let decoded = image::load_from_memory(&bmp).expect("转换后的 BMP 应可解码");
    assert_eq!((decoded.width(), decoded.height()), (4, 4));

    let original_bmp = encode_sample(6, 5, image::ImageFormat::Bmp);
    let dib = &original_bmp[14..];
    let converted = dib_to_bmp(dib).expect("无掩码 DIB 应能转 BMP");
    let decoded = image::load_from_memory(&converted).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (6, 5));
}

#[::core::prelude::v1::test]
fn dib_v5_bitfields_does_not_skip_extra_masks() {
    // 回归：旧 GPUI 读取器对所有 BI_BITFIELDS 额外加 12 字节偏移，V5 头（124）会错位。
    let v5 = sample_dib(124, 3, 0);
    let bmp = dib_to_bmp(&v5).expect("V5+BI_BITFIELDS 应能转 BMP");
    assert_eq!(u32::from_le_bytes(bmp[10..14].try_into().unwrap()), 14 + 124);
    let decoded = image::load_from_memory(&bmp).expect("V5 转换后的 BMP 应可解码");
    assert_eq!((decoded.width(), decoded.height()), (4, 4));

    // BI_ALPHABITFIELDS(6)：转成 BI_BITFIELDS(3) 并按头后 16 字节跳过掩码。
    let alpha_bf = sample_dib(40, 6, 16);
    let bmp = dib_to_bmp(&alpha_bf).expect("BI_ALPHABITFIELDS 应能转 BMP");
    assert_eq!(u32::from_le_bytes(bmp[10..14].try_into().unwrap()), 14 + 40 + 16);
    assert_eq!(
        u32::from_le_bytes(bmp[14 + 16..14 + 20].try_into().unwrap()),
        3
    );
    let decoded = image::load_from_memory(&bmp).expect("转换后的 BMP 应可解码");
    assert_eq!((decoded.width(), decoded.height()), (4, 4));
}

#[::core::prelude::v1::test]
fn clipboard_image_file_candidates_filter_extensions_and_prepare_from_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let txt = tmp.path().join("note.txt");
    std::fs::write(&txt, b"not an image").unwrap();
    let missing = tmp.path().join("missing.png");
    let upper = tmp.path().join("Photo.WEBP");
    std::fs::write(&upper, encode_sample(12, 8, image::ImageFormat::Png)).unwrap();
    let png = tmp.path().join("real.png");
    let png_bytes = encode_sample(20, 10, image::ImageFormat::Png);
    std::fs::write(&png, &png_bytes).unwrap();

    assert_eq!(
        pick_image_file(&[txt.clone(), missing.clone(), upper.clone(), png.clone()]),
        Some(upper.clone())
    );
    assert_eq!(pick_image_file(&[txt.clone(), missing.clone()]), None);

    let id_before = source_id_file(&png);
    let prepared = prepare_input(ClipboardImageInput::File(png.clone())).unwrap();
    assert_eq!(prepared.bytes, png_bytes);
    assert_eq!((prepared.width, prepared.height), (20, 10));
    // 同一路径内容不变 id 稳定；修改后 id 变化，避免沿用旧忽略记录。
    assert_eq!(source_id_file(&png), id_before);
    std::fs::write(&png, encode_sample(21, 10, image::ImageFormat::Png)).unwrap();
    assert_ne!(source_id_file(&png), id_before);
}
